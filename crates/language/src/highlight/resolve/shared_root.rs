use codemirror_view::view::stock_paint::ViewPaint;

use super::{
    Declarations, HighlightContext, HighlightLayer, HighlightProperties, HighlightResets,
    HighlightStyle, HighlightTag, HighlightTheme, ScopeInput, first_fallback,
};

/// Host-owned paint order for typed syntax and stock view modules. Each root
/// starts empty. It retains mounted modules until the host drops the root,
/// even if an editor closes or removes a layer. Only styles selected by the
/// editor being painted can contribute to its syntax spans.
///
/// This models `style-mod` 4.1.5 module ordering, not CSS selectors or layout.
/// The host supplies token tags, scope, and appearance.
#[derive(Debug, Default)]
pub struct HighlightPaintRoot<'a> {
    // Lower paint precedence first, like the modules in a stylesheet.
    modules: Vec<PaintModule<'a>>,
}

/// One registration in the shared mount order. Syntax equality compares
/// definition identity, not just the resolved properties.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum PaintModule<'a> {
    Syntax(HighlightStyle<'a>),
    View(ViewPaint),
}

impl<'a> PaintModule<'a> {
    pub fn syntax(layer: HighlightLayer<'a>) -> Option<Self> {
        match layer {
            HighlightLayer::Active(style) | HighlightLayer::Fallback(style)
                if !style.rules.is_empty()
                    || style.all != HighlightProperties::EMPTY
                    || style.all_resets != HighlightResets::NONE =>
            {
                Some(Self::Syntax(style))
            }
            // A host overlay or an empty definition can affect selection,
            // but has no style module.
            _ => None,
        }
    }
}

impl PartialEq for PaintModule<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Syntax(a), Self::Syntax(b)) => a.same_definition(b),
            (Self::View(a), Self::View(b)) => a == b,
            _ => false,
        }
    }
}

impl<'a> HighlightPaintRoot<'a> {
    /// Mount an editor's layers in extension precedence order. Call this when
    /// an editor joins the root. Fallback and appearance-restricted definitions
    /// mount even when they are not selected for paint.
    ///
    /// Mounting can change the paint of other editors in this root. The host
    /// must use the new order when painting them. There is no unmount step.
    pub fn mount(&mut self, layers: &[HighlightLayer<'a>]) {
        self.mount_order(definitions(layers));
    }

    #[doc(hidden)]
    pub fn mount_modules(&mut self, modules: &[PaintModule<'a>]) {
        self.mount_order(modules.iter().copied());
    }

    fn mount_order(&mut self, modules: impl DoubleEndedIterator<Item = PaintModule<'a>>) {
        // EditorView reverses the input to StyleModule.mount. Keep all
        // registrations in that sequence, even repeated definitions.
        let mut cursor = 0;
        for module in modules.rev() {
            if let Some(index) = self.modules.iter().position(|m| *m == module) {
                if index >= cursor {
                    cursor = index + 1;
                    continue;
                }
                self.modules.remove(index);
                cursor -= 1;
            }
            self.modules.insert(cursor, module);
            cursor += 1;
        }
    }

    /// Mount the current layers only if this editor's ordered list of typed
    /// definitions changed. Pass the same editor's previous and current
    /// layers. An ordinary document edit or an appearance-only change does
    /// not remount the modules.
    pub fn update_mount(
        &mut self,
        previous: &[HighlightLayer<'a>],
        current: &[HighlightLayer<'a>],
    ) {
        if definitions(previous).ne(definitions(current)) {
            self.mount(current);
        }
    }

    #[doc(hidden)]
    pub fn update_modules(&mut self, previous: &[PaintModule<'a>], current: &[PaintModule<'a>]) {
        if previous != current {
            self.mount_modules(current);
        }
    }

    /// Read the mounted view modules, highest paint precedence first.
    #[doc(hidden)]
    pub fn view_modules(&self) -> impl Iterator<Item = ViewPaint> + Clone + '_ {
        self.modules
            .iter()
            .rev()
            .filter_map(|module| match *module {
                PaintModule::View(view) => Some(view),
                PaintModule::Syntax(_) => None,
            })
    }

    /// Resolve one span using this editor's current layers and a scope tag.
    /// Call after mounting; typed definitions not mounted here cannot paint.
    ///
    /// A host-resolved layer has no module identity. It does not mount or
    /// reorder definitions, but still suppresses fallback. Its set properties
    /// override typed paint as a local overlay. Among such overlays, the first
    /// layer to set a property wins.
    #[must_use]
    pub fn highlighting_for(
        &self,
        layers: &[HighlightLayer<'_>],
        tags: &[HighlightTag],
        scope: Option<&HighlightTag>,
        theme: HighlightTheme,
    ) -> HighlightProperties {
        self.highlighting_for_scope(layers, tags, ScopeInput::Tag(scope), theme)
    }

    /// Resolve one span with parsed language, root, and facet scopes instead
    /// of a scope tag. Otherwise the rules are the same as in
    /// [`Self::highlighting_for`].
    #[must_use]
    pub fn highlighting_for_context(
        &self,
        layers: &[HighlightLayer<'_>],
        tags: &[HighlightTag],
        context: Option<HighlightContext>,
        theme: HighlightTheme,
    ) -> HighlightProperties {
        self.highlighting_for_scope(layers, tags, ScopeInput::Parsed(context), theme)
    }

    fn highlighting_for_scope(
        &self,
        layers: &[HighlightLayer<'_>],
        tags: &[HighlightTag],
        scope: ScopeInput<'_>,
        theme: HighlightTheme,
    ) -> HighlightProperties {
        if !layers.iter().any(|layer| layer.is_active(theme)) {
            return first_fallback(layers)
                .filter(|style| self.modules.contains(&PaintModule::Syntax(*style)))
                .map_or(HighlightProperties::EMPTY, |style| {
                    style.resolve_in(tags, scope).properties()
                });
        }

        let mut output = Declarations::default();
        for module in &self.modules {
            if let PaintModule::Syntax(style) = module
                && style.active_in(theme)
                && layers.iter().any(|layer| {
                    matches!(layer, HighlightLayer::Active(active) if style.same_definition(active))
                })
            {
                output.apply(style.resolve_in(tags, scope));
            }
        }
        for layer in layers.iter().rev() {
            if let HighlightLayer::Resolved(properties) = *layer {
                output.apply(Declarations::new(properties, HighlightResets::NONE));
            }
        }
        output.properties()
    }
}

fn definitions<'s, 'a>(
    layers: &'s [HighlightLayer<'a>],
) -> impl DoubleEndedIterator<Item = PaintModule<'a>> + use<'s, 'a> {
    layers.iter().copied().filter_map(PaintModule::syntax)
}
