# Read UTF-16 display runs from Rust. All positions sent back are document offsets.
$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName PresentationFramework
Add-Type -Path "$PSScriptRoot/../../../src/native/wpf/ProjectedTextLayout.cs" -ReferencedAssemblies @(
    [Windows.Controls.TextBlock].Assembly.Location, [Windows.Media.Visual].Assembly.Location,
    [Windows.Point].Assembly.Location, [System.Xaml.XamlReader].Assembly.Location, 'System.dll', 'System.Core.dll'
)
$params = [Windows.Interop.HwndSourceParameters]::new('Commands projected motion')
$params.WindowStyle = -2147483648
$params.SetSize(512,512)
$window = [Windows.Interop.HwndSource]::new($params)
$root = [Windows.Controls.Grid]::new()
$root.Background = [Windows.Media.Brushes]::White
$lines = [Windows.Controls.StackPanel]::new()
$marks = [Windows.Controls.Canvas]::new()
$marks.IsHitTestVisible = $false
$background = [Windows.Controls.Canvas]::new()
$background.IsHitTestVisible = $false
[void]$root.Children.Add($background)
[void]$root.Children.Add($lines)
[void]$root.Children.Add($marks)
$window.RootVisual = $root
$blocks = @()
function Layout($q) {
    $lines.Children.Clear(); $marks.Children.Clear()
    $script:layout = [CodeMirror.Native.ProjectedTextLayout]::new($root)
    $widgets = [Collections.ArrayList]::new()
    $script:blocks = @(foreach ($line in $q.lines) {
        $b = [Windows.Controls.TextBlock]::new()
        $b.FontFamily = 'Arial'; $b.FontSize = 16; $b.LineHeight = 24
        $b.LineStackingStrategy = 'BlockLineHeight'; $b.TextWrapping = 'Wrap'
        if ($q.rtl) { $b.FlowDirection = 'RightToLeft' }
        $b.Width = $q.width; $b.HorizontalAlignment = 'Left'
        $layout.AddLine($b,$line.from,$line.to)
        foreach ($run in $line.runs) {
            if ($null -ne $run.text) {
                $layout.AddText($run.from,$run.to,$run.text)
            } else {
                $box = [Windows.Controls.Border]::new()
                $box.Width = $run.width; $box.Height = 12; $box.Background = [Windows.Media.Brushes]::Navy
                $layout.AddWidget($run.from,$run.to,$box,$true)
                [void]$widgets.Add(@{box=$box; from=$run.from; to=$run.to})
            }
        }
        [void]$lines.Children.Add($b)
        @{b=$b; from=$line.from}
    })
    $sz = [Windows.Size]::new($q.width,512); $root.Measure($sz); $root.Arrange([Windows.Rect]::new($sz)); $root.UpdateLayout()
    $last = $blocks[-1].b
    $bottom = $last.TranslatePoint([Windows.Point]::new(0,$last.ActualHeight),$root).Y
    $origin = $lines.TranslatePoint([Windows.Point]::new(0,0),$root)
    $textHeight = (Box ([int]$blocks[0].from) 1)[2]
    @{ frame = @($origin.X,$origin.Y,($origin.X+$lines.ActualWidth),$bottom,$textHeight); heights = @(foreach ($line in $blocks) { $line.b.ActualHeight }); rtl = $blocks[0].b.FlowDirection -eq 'RightToLeft';
        widgets = @(foreach ($w in $widgets) {
            $box = $w.box; $pt = $box.TranslatePoint([Windows.Point]::new(0,0),$root)
            ,@($w.from,$w.to,$pt.X,$pt.Y,$box.ActualWidth,$box.ActualHeight)
        }) }
}
function Box([int]$pos,[int]$side) {
    $r = $layout.Caret($pos,$side)
    @($r.X,$r.Y,$r.Height)
}
function Selection($q) {
    foreach ($r in $layout.Selection($q.from,$q.to)) { ,@($r.Left,$r.Top,$r.Right,$r.Bottom) }
}
function Paint($q) {
    $marks.Children.Clear(); $background.Children.Clear()
    foreach ($r in $q.rects) {
        $bar = [Windows.Shapes.Rectangle]::new(); $bar.Width = $r[2]; $bar.Height = $r[3]
        $bar.Fill = switch ($r[4]) {
            'cm-cursor cm-cursor-primary' { [Windows.Media.Brushes]::Red }
            'cm-cursor cm-cursor-secondary' { [Windows.Media.Brushes]::Blue }
            'cm-selectionBackground' { [Windows.Media.Brushes]::PaleGreen }
            default { throw "Unknown marker $($r[4])" }
        }
        # Keep the caret stroke inside the clip at the physical right edge.
        $x = if ($r[4].StartsWith('cm-cursor ')) { [Math]::Min($r[0], $root.ActualWidth-$bar.Width) } else { $r[0] }
        [Windows.Controls.Canvas]::SetLeft($bar,$x); [Windows.Controls.Canvas]::SetTop($bar,$r[1]);
        $layer = if ($r[4] -eq 'cm-selectionBackground') { $background } else { $marks }
        [void]$layer.Children.Add($bar)
    }
    $root.UpdateLayout()
    $image = [Windows.Media.Imaging.RenderTargetBitmap]::new([int]$root.ActualWidth,512,96,96,[Windows.Media.PixelFormats]::Pbgra32)
    $image.Render($root); $pixels=[int[]]::new($image.PixelWidth * 512); $image.CopyPixels($pixels,4*$image.PixelWidth,0)
    $colors = @(($pixels -contains -65536),($pixels -contains -16776961),($pixels -contains -6751336))
    $samples = @(if ($q.positions.Count) {
        # Sample the actual selection layer at glyph centers, before glyph ink.
        $layer = [Windows.Media.Imaging.RenderTargetBitmap]::new($image.PixelWidth,512,96,96,[Windows.Media.PixelFormats]::Pbgra32)
        $layer.Render($background); $layer.CopyPixels($pixels,4*$layer.PixelWidth,0)
        foreach ($pos in $q.positions) {
            foreach ($r in $layout.Selection($pos,($pos+1))) {
                $x = $r.X + $r.Width/2; $y = $r.Y + $r.Height/2
                $index = [int][Math]::Floor($x) + [int][Math]::Floor($y)*$layer.PixelWidth
                ,@($pos,$x,$y,($pixels[$index] -eq -6751336))
            }
        }
    })
    @{ colors=$colors; samples=$samples }
}
# Deliver routed WPF key events only to this hidden control. Track the
# injected modifier transitions; do not change global keyboard state.
$held = [Collections.Generic.HashSet[string]]::new()
$root.AddHandler([Windows.Input.Keyboard]::PreviewKeyDownEvent,[Windows.Input.KeyEventHandler]{param($sender,$e)
    if ($e.Key -in 'LeftShift','LeftCtrl','LeftAlt') { [void]$held.Add($e.Key.ToString()) }
    else { $script:observed = @([Windows.Input.KeyInterop]::VirtualKeyFromKey($e.Key),$held.Contains('LeftShift'),$held.Contains('LeftCtrl'),$held.Contains('LeftAlt')) }
    $e.Handled = $true
})
$root.AddHandler([Windows.Input.Keyboard]::PreviewKeyUpEvent,[Windows.Input.KeyEventHandler]{param($sender,$e)
    [void]$held.Remove($e.Key.ToString()); $e.Handled = $true
})
function Key($q) {
    $keys = @(foreach ($name in $q.chord.Split('-')) {
        switch ($name) { 'Shift' {'LeftShift'} 'Ctrl' {'LeftCtrl'} 'Alt' {'LeftAlt'} default {$name.Replace('Arrow','')} }
    })
    $script:observed = $null
    foreach ($up in $false,$true) {
        if ($up) { [array]::Reverse($keys) }
        foreach ($key in $keys) {
            $ev = [Windows.Input.KeyEventArgs]::new([Windows.Input.Keyboard]::PrimaryDevice,$window,[Environment]::TickCount,[Windows.Input.Key]$key)
            $ev.RoutedEvent = if ($up) { [Windows.Input.Keyboard]::PreviewKeyUpEvent } else { [Windows.Input.Keyboard]::PreviewKeyDownEvent }
            $lines.Children[0].RaiseEvent($ev)
        }
    }
    if ($held.Count -or !$observed) { throw "Incomplete WPF key delivery: $($q.chord)" }
    $observed
}
try {
    while ($null -ne ($message = [Console]::ReadLine())) {
        $q = ConvertFrom-Json $message
        $result = @(switch ($q.op) {
            'key' { Key $q }
            'layout' { Layout $q }
            'box' { Box $q.pos $q.side }
            'viewport' { $root.ActualHeight }
            'hit' { $layout.Hit($q.x,$q.y) }
            'selection' { Selection $q }
            'paint' { Paint $q }
            default { throw "Unknown operation $($q.op)" }
        })
        [Console]::WriteLine((ConvertTo-Json -Compress -Depth 6 -InputObject $result))
    }
} finally { $window.Dispose() }
