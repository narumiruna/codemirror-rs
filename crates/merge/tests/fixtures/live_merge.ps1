# Live WPF replay, driven by tests/live_merge.rs. The hidden HWND installs
# native control templates. All returned coordinates come from arranged visuals.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$size = [Windows.Size]::new(320,100)
$params = [Windows.Interop.HwndSourceParameters]::new('Native merge replay')
$params.WindowStyle = -2147483648
$params.SetSize(320,100)
$hwnd = [Windows.Interop.HwndSource]::new($params)
$scroll = [Windows.Controls.ScrollViewer]::new()
$scroll.VerticalScrollBarVisibility = 'Hidden'
$scroll.HorizontalScrollBarVisibility = 'Disabled'
$hwnd.RootVisual = $scroll
$em = [Windows.Media.FormattedText]::new('0',[Globalization.CultureInfo]::InvariantCulture,[Windows.FlowDirection]::LeftToRight,[Windows.Media.Typeface]::new('Consolas'),16,[Windows.Media.Brushes]::Black,1.0)
$width = $em.Width * 10.5
function Layout {
    $scroll.Measure($size)
    $scroll.Arrange([Windows.Rect]::new($size))
    $scroll.UpdateLayout()
}
function Row($content) {
    $el = [Windows.Controls.TextBlock]::new()
    $el.Text = $content
    $el.TextWrapping = 'Wrap'
    $el.FontFamily = 'Consolas'
    $el.FontSize = 16
    $el.LineHeight = 20
    $el.LineStackingStrategy = 'BlockLineHeight'
    $el.MinHeight = 20
    return $el
}
function Top($el) { return $el.TranslatePoint([Windows.Point]::new(0,0),$scroll).Y }
function Paint {
    $bitmap = [Windows.Media.Imaging.RenderTargetBitmap]::new(320,100,96,96,[Windows.Media.PixelFormats]::Pbgra32)
    $bitmap.Render($scroll)
    $pixels = [int[]]::new(320*100)
    $bitmap.CopyPixels($pixels,4*320,0)
    if (!($pixels -contains -16777216)) { throw 'No black glyph pixels in native viewport' }
}
$widgetCache = @{}
$customNodes = @{}; $mount = [Windows.Controls.StackPanel]::new()
$previous = $null
while ($null -ne ($wire = [Console]::ReadLine())) {
    $req = ConvertFrom-Json $wire
    switch ($req.op) {
        pair {
            $strip = [Windows.Controls.StackPanel]::new()
            $strip.Orientation = 'Horizontal'
            $panes = @([Windows.Controls.StackPanel]::new(),[Windows.Controls.StackPanel]::new())
            $buttons = [Windows.Controls.Canvas]::new()
            $buttons.Width = 30
            [void]$strip.Children.Add($panes[0]); [void]$strip.Children.Add($buttons); [void]$strip.Children.Add($panes[1]);
            for ($p=0;$p -lt 2;$p++) {
                $panes[$p].Width = $width
                foreach ($line in $req.lines[$p]) { [void]$panes[$p].Children.Add((Row $line)) }
            }
            $scroll.Content = $strip; Layout
            $reply = $true
        }
        edit {
            # Edit in a mounted native TextBox. Commit its buffer back to the
            # Rust pane through the wire before Rust requests a new layout.
            $pane = $panes[$req.pane]; $row = $pane.Children[0]
            $editor = [Windows.Controls.TextBox]::new(); $editor.Text = $row.Text
            $pane.Children.RemoveAt(0); $pane.Children.Insert(0,$editor); Layout
            $editor.SelectAll(); $editor.SelectedText = $req.text; $reply = $editor.Text
            $row.Text = $reply; $pane.Children.RemoveAt(0); $pane.Children.Insert(0,$row); Layout
        }
        measure {
            if ($null -ne $req.scroll) { $scroll.ScrollToVerticalOffset($req.scroll); Layout }
            $reply = @{top=$scroll.VerticalOffset; heights=@(foreach ($pane in $panes) { ,@($pane.Children | ForEach-Object { $_.ActualHeight }) })}
        }
        show {
            for ($p=0;$p -lt 2;$p++) {
                $pane = $panes[$p]
                for ($i=0;$i -lt $pane.Children.Count;$i++) { $pane.Children[$i].Margin = [Windows.Thickness]::new(0,$req.pads[$p][$i],0,0) }
            }
            $buttons.Children.Clear()
            foreach ($data in $req.buttons) {
                $btn = [Windows.Controls.Button]::new(); $btn.Tag = $data[0]; $btn.Content = '>'; $btn.Height = 22
                [Windows.Controls.Canvas]::SetTop($btn,$data[1]); [void]$buttons.Children.Add($btn)
            }
            Layout; $scroll.ScrollToVerticalOffset($req.scroll); Layout; Paint
            $visible = @($buttons.Children | Where-Object { $y = Top $_; ($y -lt 100) -and ($y+$_.ActualHeight -gt 0) } | ForEach-Object { $_.Tag }) -join ','
            if (!$visible) { $visible = '-' }
            $reply = @($scroll.VerticalOffset,(Top $panes[0].Children[$req.line]),(Top $panes[1].Children[$req.line]),$visible) -join "`t"
        }
        framePanes {
            $strip = [Windows.Controls.StackPanel]::new(); $strip.Orientation = 'Horizontal'
            $rows = @()
            foreach ($i in 0,1) {
                $pane = [Windows.Controls.StackPanel]::new(); $pane.Width = $width
                $pane.VerticalAlignment = 'Top'
                $el = Row $req.text[$i]; $el.LineHeight = $req.lineHeights[$i]
                [void]$pane.Children.Add($el)
                foreach ($height in $req.spacers[$i]) {
                    $block = [Windows.Controls.Border]::new(); $block.Height = $height; [void]$pane.Children.Add($block)
                }
                [void]$strip.Children.Add($pane); $rows += $pane
            }
            $scroll.Content = $strip; Layout; Paint
            $reply = @(foreach ($el in $rows) { ,@($el.ActualWidth,(Top $el),$el.ActualHeight) })
        }
        splitBlocks {
            $strip = [Windows.Controls.StackPanel]::new(); $strip.Orientation = 'Horizontal'
            $stacks = @(); $all = @()
            foreach ($rows in $req.panes) {
                $pane = [Windows.Controls.StackPanel]::new(); $pane.Width = $width
                if ($req.origins) { $pane.Margin = [Windows.Thickness]::new(0,$req.origins[$stacks.Count],0,0) }
                foreach ($r in $rows) {
                    if ($r.kind -eq 'widget') { $el = [Windows.Controls.Button]::new(); $el.Content = '2 unchanged lines'; $el.Height = 32 }
                    elseif ($r.kind -eq 'spacer') { $el = [Windows.Controls.Border]::new(); $el.Height = $r.height }
                    else { $el = Row $r.text }
                    [void]$pane.Children.Add($el)
                }
                [void]$strip.Children.Add($pane); $stacks += $pane
            }
            $scroll.Content = $strip; Layout; $scroll.ScrollToVerticalOffset(0); Layout; Paint
            foreach ($stackPane in $stacks) { $all += ,@($stackPane.Children | ForEach-Object { @{'top'=(Top $_);'height'=$_.ActualHeight} }) }
            $reply = $all
        }
        editVirtual {
            $scope = $scroll.Content; [Windows.Input.FocusManager]::SetIsFocusScope($scope,$true)
            $editor = [Windows.Controls.TextBox]::new(); $editor.AcceptsReturn = $true
            [Windows.Controls.Canvas]::SetTop($editor,$scroll.VerticalOffset); [void]$scope.Children.Add($editor); Layout
            if ($req.focus) { [Windows.Input.FocusManager]::SetFocusedElement($scope,$editor) }
            else { [Windows.Input.FocusManager]::SetFocusedElement($scope,$null) }
            $editor.SelectedText = $req.text
            $reply = @{focus=[object]::ReferenceEquals($editor,[Windows.Input.FocusManager]::GetFocusedElement($scope)); text=$editor.Text.Replace("`r`n","`n"); scroll=$scroll.VerticalOffset}
            $scope.Children.Remove($editor)
        }
        virtualFrame {
            # No FrameworkElement for an unknown row. Leave its estimated space
            # in the canvas and report only heights of arranged TextBlocks.
            $canvas = [Windows.Controls.Canvas]::new(); $canvas.Height = $req.height
            $scroll.Content = $canvas; $measured = @(); $next = @()
            for ($p=0;$p -lt 2;$p++) {
                $ys = $null
                foreach ($r in $req.panes[$p]) {
                    $el = Row $r.text; $el.Width = $em.Width*$req.widths[$p]
                    [Windows.Controls.Canvas]::SetLeft($el,$p*100); [Windows.Controls.Canvas]::SetTop($el,$r.y)
                    [void]$canvas.Children.Add($el); if ($r.next) { $ys = $el }
                }
                $next += ,$ys
            }
            Layout; $scroll.ScrollToVerticalOffset($req.scroll); Layout; Paint
            $measured = @($canvas.Children | ForEach-Object { $_.ActualHeight })
            $reply = @{heights=$measured; scroll=$scroll.VerticalOffset; y=@(foreach ($node in $next){if ($node){Top $node}else{$null}})}
        }
        bodySetup {
            $root = [Windows.Controls.StackPanel]::new(); $slots = @{}
            foreach ($slot in @('a','b')) { $slots[$slot] = [Windows.Controls.StackPanel]::new(); [void]$root.Children.Add($slots[$slot]) }
            $scroll.Content = $root; $bodies = @{}; Layout; $reply = $true
        }
        bodyFactory {
            $body = [Windows.Controls.StackPanel]::new(); $body.Orientation = 'Horizontal'
            foreach ($name in @('accept','reject')) {
                $button = [Windows.Controls.Button]::new(); $button.Content = $name; $button.Tag = $req.id + ':' + $name
                $button.Add_Click({param($sender,$e) $script:clicked = $sender.Tag; $e.Handled = $true})
                [void]$body.Children.Add($button)
            }
            $bodies[$req.id] = $body; $reply = $body.Children.Count
        }
        bodyMount {
            $body = $bodies[$req.id]; if ($body.Parent) { $body.Parent.Children.Remove($body) }
            if ($req.slot) { [void]$slots[$req.slot].Children.Add($body) }
            Layout; if ($req.slot) {Paint}
            $reply = @([object]::ReferenceEquals($body.Parent,$slots['a']),[object]::ReferenceEquals($body.Parent,$slots['b']))
        }
        bodyReject {
            $body = $bodies[$req.id]; $script:clicked = $null
            if ($req.saved -or [Windows.PresentationSource]::FromVisual($body)) {
                $body.Children[1].RaiseEvent([Windows.RoutedEventArgs]::new([Windows.Controls.Button]::ClickEvent))
            }
            $reply = $script:clicked
        }
        factory {
            $button = [Windows.Controls.Button]::new(); $button.Tag = $req.id; $button.Content = $req.kind
            $button.Add_Click({param($sender,$eventArgs) $script:clicked = $sender.Tag; $eventArgs.Handled = $true})
            $customNodes[$req.id] = $button; $reply = $req.id
        }
        attach {
            $mount.Children.Clear(); $scroll.Content = $mount
            foreach ($id in $req.ids) { [void]$mount.Children.Add($customNodes[$id]) }
            Layout; if ($mount.Children.Count) { Paint }
            $reply = @($mount.Children | ForEach-Object {$_.Tag}) -join ','
        }
        connected { $reply = $null -ne $customNodes[$req.id].Parent }
        activate {
            $button = $customNodes[$req.id]; $script:clicked = $null
            if ($button.Parent) { $button.RaiseEvent([Windows.RoutedEventArgs]::new([Windows.Controls.Button]::ClickEvent)) }
            $reply = $script:clicked
        }
        viewport {
            if ($stack) { $stack.Children.Clear() }
            $stack = [Windows.Controls.StackPanel]::new(); $scroll.Content = $stack
            foreach ($s in $req.lines) { [void]$stack.Children.Add((Row $s)) }
            Layout; $scroll.ScrollToVerticalOffset($req.scroll); Layout
            $indices = @(for ($i=0;$i -lt $stack.Children.Count;$i++) {
                $el = $stack.Children[$i]; $y = Top $el
                if ($y -lt $scroll.ViewportHeight -and $y + $el.ActualHeight -gt 0) { $i }
            })
            $reply = @($indices[0],$indices[-1])
        }
        widget {
            $w = $null; $item = $req.item
            if ($item) {
                $w = $widgetCache[$item.id]
                if (!$w) {
                    $w = [Windows.Controls.StackPanel]::new(); $widgetCache[$item.id] = $w
                    $actions = [Windows.Controls.StackPanel]::new(); $actions.Orientation = 'Horizontal'
                    foreach ($name in $item.controls) { $btn = [Windows.Controls.Button]::new(); $btn.Name = $name; $btn.Content = $name; [void]$actions.Children.Add($btn) }
                    [void]$w.Children.Add($actions)
                    foreach ($s in $item.rows) { [void]$w.Children.Add((Row $s)) }
                }
                $position = 0
                for ($i=0;$i -lt $item.line;$i++) { $position += $stack.Children[$i].Text.Length + 1 }
                $stack.Children.Insert($item.line,$w)
            }
            Layout
            if ($null -eq $w) { $reply = "-`t-`t-`tfalse"; if ($previous -and $previous.Parent) { throw 'Offscreen widget still mounted' } }
            else {
                Paint
                if ((Top $w) -lt 0 -or (Top $w) -ge 100) { throw 'Expected mounted visible widget' }
                $same = [object]::ReferenceEquals($w,$previous); $previous = $w
                $labels = @($w.Children[0].Children | ForEach-Object { $_.Name }) -join ','
                $texts = @($w.Children | Select-Object -Skip 1 | ForEach-Object { $_.Text })
                $reply = @($position,(ConvertTo-Json -InputObject $texts -Compress),$labels,$same.ToString().ToLowerInvariant()) -join "`t"
            }
        }
        default { throw "Invalid request $($req.op)" }
    }
    if ($null -eq $reply) { [Console]::WriteLine('null') }
    else { [Console]::WriteLine((ConvertTo-Json -InputObject $reply -Compress -Depth 5)) }
}
