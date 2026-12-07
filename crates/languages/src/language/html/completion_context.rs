//! Resolve the published HTML tree for completion and tag input.

use std::sync::Arc;

use crate::{
    Assoc, ConfigurationError,
    language::{
        TemplateBaseOverlay,
        angular::{AngularUnitSyntax, angular_syntax_utf16},
        lezer::SyntaxNode,
        markdown::{MarkdownUnitHtml, MarkdownUnitSyntax, markdown_syntax_utf16},
        php::{PhpUnitSyntax, php_syntax_utf16},
        template_units::{self, TemplateUnitSyntax},
        vue::{VueUnitSyntax, vue_syntax_utf16},
    },
    utf16::EditorState,
};

use super::{HtmlUnitMount, HtmlUnitSyntax, SparseHtml, html_syntax_utf16};

pub(in crate::language) enum HtmlCompletionContext {
    Html(Arc<HtmlUnitSyntax>),
    Angular(Arc<AngularUnitSyntax>),
    Vue(Arc<VueUnitSyntax>),
}

impl HtmlCompletionContext {
    pub(in crate::language) fn active(
        state: &EditorState,
    ) -> Result<Option<Self>, ConfigurationError> {
        if let Some(html) = html_syntax_utf16(state)? {
            Ok(Some(Self::Html(html)))
        } else if let Some(angular) = angular_syntax_utf16(state)? {
            Ok(Some(Self::Angular(angular)))
        } else {
            Ok(vue_syntax_utf16(state)?.map(Self::Vue))
        }
    }

    pub(in crate::language) fn host(&self) -> &HtmlUnitSyntax {
        match self {
            Self::Html(html) => html,
            Self::Angular(angular) => angular.host(),
            Self::Vue(vue) => vue.host(),
        }
    }

    /// A whole template replacement hides the HTML node and its value mounts.
    fn host_before(&self, pos: usize) -> Option<&HtmlUnitSyntax> {
        let replaced = match self {
            Self::Html(_) => false,
            Self::Angular(angular) => angular.region_at(pos, Assoc::Before).is_some(),
            Self::Vue(vue) => vue.template_at(pos, Assoc::Before).is_some(),
        };
        (!replaced).then(|| self.host())
    }

    pub(in crate::language) fn mount_before(&self, pos: usize) -> Option<&HtmlUnitMount> {
        self.host_before(pos)?.completion_mount_at(pos)
    }
}

pub(in crate::language) fn markdown_mount_before(
    syntax: &MarkdownUnitSyntax,
    pos: usize,
) -> Option<(&MarkdownUnitHtml, &HtmlUnitMount)> {
    let html = syntax.html_overlay_at(pos, Assoc::Before).ok()??;
    let mount = html.mount_at(pos, Assoc::Before)?;
    (mount.range().start < pos).then_some((html, mount))
}

pub(in crate::language) enum SparseCompletionContext {
    Php(Arc<PhpUnitSyntax>),
    Template(Arc<TemplateUnitSyntax>),
}

impl SparseCompletionContext {
    pub(in crate::language) fn active(
        state: &EditorState,
    ) -> Result<Option<Self>, ConfigurationError> {
        if let Some(php) = php_syntax_utf16(state)? {
            return Ok(php.base_overlay().is_some().then_some(Self::Php(php)));
        }
        Ok(template_units::syntax_utf16(state)?.and_then(|template| {
            template
                .base_overlay()
                .is_some()
                .then_some(Self::Template(template))
        }))
    }

    pub(in crate::language) fn base_before(&self, pos: usize) -> Option<&TemplateBaseOverlay> {
        let base = match self {
            Self::Php(php) => php.base_overlay()?,
            Self::Template(template) => template.base_overlay()?,
        };
        base.contains(pos, Some(Assoc::Before)).then_some(base)
    }

    fn html_before(&self, pos: usize) -> Option<&SparseHtml> {
        let html = match self {
            Self::Php(php) => &php.html()?.syntax,
            Self::Template(template) => &template.html_overlay()?.syntax,
        };
        html.contains(pos, Some(Assoc::Before)).then_some(html)
    }

    pub(in crate::language) fn mount_before(
        &self,
        pos: usize,
    ) -> Option<(&SparseHtml, &HtmlUnitMount)> {
        let html = self.html_before(pos)?;
        let mount = html.mount_at(pos, Assoc::Before)?;
        (mount.range().start < pos).then_some((html, mount))
    }
}

pub(in crate::language) enum HtmlMarkupContext {
    Host(HtmlCompletionContext),
    Markdown(Arc<MarkdownUnitSyntax>),
    Sparse(SparseCompletionContext),
}

impl HtmlMarkupContext {
    pub(in crate::language) fn active(
        state: &EditorState,
    ) -> Result<Option<Self>, ConfigurationError> {
        if let Some(host) = HtmlCompletionContext::active(state)? {
            Ok(Some(Self::Host(host)))
        } else if let Some(markdown) = markdown_syntax_utf16(state)? {
            Ok(Some(Self::Markdown(markdown)))
        } else {
            Ok(SparseCompletionContext::active(state)?.map(Self::Sparse))
        }
    }

    pub(in crate::language) fn root_before(
        &self,
        pos: usize,
        enters_mount: impl FnOnce(&HtmlUnitMount) -> bool,
    ) -> Option<SyntaxNode<'_>> {
        match self {
            Self::Host(host) => {
                let html = host.host_before(pos)?;
                if html.mount_at(pos, Assoc::Before).is_some_and(enters_mount) {
                    return None;
                }
                Some(html.tree().root())
            }
            // The tree spans quote gaps. Only its included ranges own input
            // and completion. Use the root in original document coordinates.
            Self::Markdown(syntax) => {
                let html = syntax.html_overlay_at(pos, Assoc::Before).ok()??;
                if html.mount_at(pos, Assoc::Before).is_some_and(enters_mount) {
                    return None;
                }
                Some(html.root_in_source())
            }
            Self::Sparse(context) => {
                let html = context.html_before(pos)?;
                if html.mount_at(pos, Assoc::Before).is_some_and(enters_mount) {
                    return None;
                }
                Some(html.root())
            }
        }
    }
}
