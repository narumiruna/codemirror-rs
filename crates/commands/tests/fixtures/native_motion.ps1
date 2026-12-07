# Native Windows test host, driven by native_motion.rs over stdin. No desktop window.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName PresentationFramework
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class WordBreak {
    [DllImport("icu.dll")] static extern IntPtr ubrk_open(int type, string locale, IntPtr text, int length, ref int error);
    [DllImport("icu.dll")] static extern void ubrk_close(IntPtr iter);
    [DllImport("icu.dll")] static extern int ubrk_next(IntPtr iter);
    [DllImport("icu.dll")] static extern int ubrk_last(IntPtr iter);
    [DllImport("icu.dll")] static extern int ubrk_previous(IntPtr iter);
    public static int Boundary(string text, bool forward) {
        int error = 0;
        IntPtr units = Marshal.StringToHGlobalUni(text), iter = IntPtr.Zero;
        try {
            iter = ubrk_open(1, "en-US", units, text.Length, ref error);
            if (error > 0 || iter == IntPtr.Zero) throw new Exception("ubrk_open: " + error);
            if (!forward) ubrk_last(iter);
            int pos = forward ? ubrk_next(iter) : ubrk_previous(iter);
            return pos > 0 && pos < text.Length ? pos : -1;
        } finally {
            if (iter != IntPtr.Zero) ubrk_close(iter);
            Marshal.FreeHGlobal(units);
        }
    }
}
'@
function Decode($hex) {
    -join $(for ($i=0; $i -lt $hex.Length; $i+=4) { [char][Convert]::ToUInt16($hex.Substring($i,4),16) })
}
$box = [Windows.Controls.TextBox]::new()
$box.FontFamily = 'Consolas'
$box.FontSize = 16
$box.TextWrapping = 'Wrap'
$box.BorderThickness = 0
$box.Padding = 0
$box.Background = [Windows.Media.Brushes]::White
$box.Foreground = [Windows.Media.Brushes]::Black
$em = [Windows.Media.FormattedText]::new('0', [Globalization.CultureInfo]::InvariantCulture,
    [Windows.FlowDirection]::LeftToRight, [Windows.Media.Typeface]::new('Consolas'), 16,
    [Windows.Media.Brushes]::Black, 1.0)
$size = [Windows.Size]::new([Math]::Ceiling(8.5 * $em.Width), 180)
# Attach to a nonvisible HWND so WPF applies the TextBox template and lays out glyphs.
$params = [Windows.Interop.HwndSourceParameters]::new('CodeMirror motion probe')
$params.WindowStyle = -2147483648 # WS_POPUP without WS_VISIBLE
$params.SetSize($size.Width,$size.Height)
$hostWindow = [Windows.Interop.HwndSource]::new($params)
$hostWindow.RootVisual = $box
while ($null -ne ($request = [Console]::ReadLine())) {
    $op, $hex, $a, $h = $request.Split(' ')
    if ($op -eq 'edge') {
        $row = $box.GetLineIndexFromCharacterIndex([int]$hex)
        $pos = $box.GetCharacterIndexFromLineIndex($row)
        if ($a -eq 'after') { $pos += $box.GetLineLength($row) }
        [Console]::WriteLine($pos)
        continue
    }
    $text = Decode $hex
    if ($op -eq 'word') {
        [Console]::WriteLine([WordBreak]::Boundary($text, ($a -eq 'after')))
        continue
    }
    $box.Text = $text
    $box.Measure($size)
    $box.Arrange([Windows.Rect]::new($size))
    $box.UpdateLayout()
    if ($op -eq 'rows') {
        $starts = for ($i=0; $i -lt $box.LineCount; $i++) { $box.GetCharacterIndexFromLineIndex($i) }
        [Console]::WriteLine(($starts -join ','))
    } elseif ($op -eq 'present') {
        $box.Select([Math]::Min([int]$a,[int]$h), [Math]::Abs([int]$a-[int]$h))
        $bitmap = [Windows.Media.Imaging.RenderTargetBitmap]::new($size.Width,$size.Height,96,96,[Windows.Media.PixelFormats]::Pbgra32)
        $bitmap.Render($box)
        $pixels = [int[]]::new($bitmap.PixelWidth * $bitmap.PixelHeight)
        $bitmap.CopyPixels($pixels, 4 * $bitmap.PixelWidth, 0)
        if (!($pixels -contains -16777216)) { throw 'No black text pixels' }
        $wire = -join ($box.Text.ToCharArray() | ForEach-Object { '{0:x4}' -f [int]$_ })
        [Console]::WriteLine("$wire $($box.SelectionStart) $($box.SelectionLength)")
    } else { throw "Unknown request: $op" }
}
