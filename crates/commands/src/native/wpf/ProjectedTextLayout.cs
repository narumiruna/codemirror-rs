// WPF coordinate adapter for UTF-16 displayed text blocks. The caller owns
// the visual tree and must finish measure/arrange before querying geometry.
using System;
using System.Collections.Generic;
using System.Globalization;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Documents;

namespace CodeMirror.Native
{
public sealed class ProjectedTextLayout
{
    sealed class Part
    {
        public int From, To;
        public Inline Inline;
        public int[] Symbols, Clusters;
        public string Text;
        public FrameworkElement Widget;
        public bool After;
        public TextPointer Pointer(int index, bool forward)
        {
            int symbol = Symbols[index];
            // The synthetic break opportunity is not the trailing edge of
            // the source space. Take that edge from the space itself.
            if (!forward && index > 0 && Text[index - 1] == ' ')
                symbol--;
            return Inline.ContentStart.GetPositionAtOffset(symbol);
        }
    }
    sealed class Line
    {
        public int From, To;
        public TextBlock Block;
        public List<Part> Parts = new List<Part>();
    }
    readonly List<Line> lines = new List<Line>();
    readonly UIElement origin;
    public ProjectedTextLayout(UIElement coordinateOrigin)
    {
        origin = coordinateOrigin;
    }

    // Supply a new, empty TextBlock styled by the host. Its own width,
    // font, line height and FlowDirection govern shaping and wrapping.
    public void AddLine(TextBlock block, int from, int to)
    {
        if (from < 0 || to < from || block.Inlines.Count != 0 || (lines.Count > 0 && lines[lines.Count - 1].To >= from))
            throw new ArgumentException("Invalid display block");
        lines.Add(new Line { From = from, To = to, Block = block });
    }
    Line Append(int from, int to)
    {
        var line = lines[lines.Count - 1];
        int next = line.Parts.Count == 0 ? line.From : line.Parts[line.Parts.Count - 1].To;
        if (from != next || to < from || to > line.To)
            throw new ArgumentException("Invalid display run");
        return line;
    }
    public void AddText(int from, int to, string text)
    {
        var line = Append(from, to);
        if (text.Length != to - from)
            throw new ArgumentException("Wrong UTF-16 run length");
        // Implement CSS break-spaces: consume the space's advance before
        // testing for a wrap, then permit a break. A normal WPF space can
        // hang outside the width. Keep WPF symbol offsets private.
        string display = text.Replace(" ", "\u00a0\u200b");
        var run = new Run(display);
        var symbols = new int[text.Length + 1];
        for (int i = 0; i < text.Length; i++)
            symbols[i + 1] = symbols[i] + (text[i] == ' ' ? 2 : 1);
        var boundaries = new List<int>(StringInfo.ParseCombiningCharacters(text));
        boundaries.Add(text.Length);
        line.Block.Inlines.Add(run);
        line.Parts.Add(new Part { From = from, To = to, Inline = run, Text = text, Symbols = symbols,
                                  Clusters = boundaries.ToArray() });
    }
    // A replacement consumes its document range. A point widget shares
    // an offset with text and owns only its associated caret side.
    public void AddWidget(int from, int to, FrameworkElement child, bool after)
    {
        var line = Append(from, to);
        var inline = new InlineUIContainer(child);
        line.Block.Inlines.Add(inline);
        line.Parts.Add(new Part { From = from, To = to, Inline = inline, Widget = child, After = after });
    }
    static Point Client(UIElement source, Point p, UIElement origin)
    {
        return source.TranslatePoint(p, origin);
    }
    Rect WidgetBox(FrameworkElement widget)
    {
        return new Rect(Client(widget, new Point(), origin),
                        Client(widget, new Point(widget.ActualWidth, widget.ActualHeight), origin));
    }
    Rect TextBox(Line line, Part part, int at, bool forward)
    {
        var pointer = part.Pointer(at - part.From, forward);
        var rect = pointer.GetCharacterRect(forward ? LogicalDirection.Forward : LogicalDirection.Backward);
        return new Rect(Client(line.Block, rect.TopLeft, origin), new Size(0, rect.Height));
    }
    static Rect Edge(Rect box, bool right)
    {
        return new Rect(right ? box.TopRight : box.TopLeft, new Size(0, box.Height));
    }
    public Rect Caret(int pos, int side)
    {
        bool forward = side > 0;
        foreach (var line in lines)
        {
            if (pos < line.From || pos > line.To)
                continue;
            Rect fallback = Rect.Empty, match = Rect.Empty;
            foreach (var p in line.Parts)
            {
                if (pos < p.From || pos > p.To)
                    continue;
                if (p.Widget != null)
                {
                    var box = WidgetBox(p.Widget);
                    bool rtl = line.Block.FlowDirection == FlowDirection.RightToLeft;
                    if (p.From == p.To)
                    {
                        if (p.After == forward)
                            return Edge(box, rtl == forward);
                    }
                    else if ((pos > p.From && pos < p.To) || forward == (pos == p.From))
                    {
                        return Edge(box, (pos != p.From) != rtl);
                    }
                    else
                        fallback = Edge(box, (pos != p.From) != rtl);
                }
                else
                {
                    bool available = forward ? pos < p.To : pos > p.From;
                    if (available)
                        match = TextBox(line, p, pos, forward);
                    else if (p.From != p.To)
                        fallback = TextBox(line, p, pos, !forward);
                }
            }
            if (!match.IsEmpty)
                return match;
            if (!fallback.IsEmpty)
                return fallback;
            if (line.From == line.To)
            {
                Rect r = line.Block.ContentStart.GetCharacterRect(LogicalDirection.Forward);
                return new Rect(Client(line.Block, r.TopLeft, origin), new Size(0, r.Height));
            }
        }
        throw new ArgumentOutOfRangeException("pos");
    }
    // Measure both sides of one shaped text cluster in logical order.
    void Cluster(Line line, Part p, int i, out Rect box, out bool ltr)
    {
        Rect a = TextBox(line, p, p.From + p.Clusters[i], true),
             b = TextBox(line, p, p.From + p.Clusters[i + 1], false);
        ltr = a.X <= b.X;
        box = new Rect(new Point(Math.Min(a.X, b.X), a.Y), new Size(Math.Abs(b.X - a.X), a.Height));
    }
    // At a shared edge two glyph boxes contain the same x. TextPointer's
    // insertion bias is not the hit glyph's side. Visit the midpoint first
    // and narrow only in base order, like the pinned view's inline scan.
    int[] HitText(Line line, Part p, double x, double y, bool retry = false)
    {
        bool baseLtr = line.Block.FlowDirection == FlowDirection.LeftToRight;
        int lo = 0, hi = p.Clusters.Length - 1;
        var seen = new HashSet<int>();
        Rect above = Rect.Empty, below = Rect.Empty;
        double closest = Double.PositiveInfinity;
        int[] hit = null;
        while (lo < hi)
        {
            int mid = lo + (hi - lo) / 2, start = mid;
            while (!seen.Add(mid))
            {
                if (++mid == hi)
                    mid = lo;
                if (mid == start)
                {
                    lo = hi;
                    break;
                }
            }
            if (lo == hi)
                break;
            Rect r;
            bool ltr;
            Cluster(line, p, mid, out r, out ltr);
            int side = 0;
            if (r.Bottom < y)
            {
                if (above.IsEmpty || above.Bottom < r.Bottom)
                    above = r;
                side = 1;
            }
            else if (r.Top > y)
            {
                if (below.IsEmpty || below.Top > r.Top)
                    below = r;
                side = -1;
            }
            else
            {
                double dx = Math.Max(0, Math.Max(r.Left - x, x - r.Right));
                if (dx < closest)
                {
                    closest = dx;
                    bool after = (x > (r.Left + r.Right) / 2) == ltr;
                    hit = new[] { p.From + p.Clusters[mid + (after ? 1 : 0)], after ? -1 : 1 };
                    if (dx == 0)
                        return hit; // No later glyph can be closer.
                }
                if (dx > 0)
                    side = ((x < r.Left) == baseLtr) ? -1 : 1;
            }
            if (!retry && ltr == baseLtr)
            {
                if (side < 0)
                    hi = mid;
                else if (side > 0)
                    lo = mid + 1;
            }
        }
        if (hit != null || retry || (below.IsEmpty && above.IsEmpty))
            return hit;
        // Between ink boxes, use the nearest row's measured glyphs.
        Rect nearest = !above.IsEmpty && (below.IsEmpty || y - above.Bottom < below.Top - y) ? above : below;
        return HitText(line, p, x, (nearest.Top + nearest.Bottom) / 2, true);
    }
    public int[] Hit(double x, double y)
    {
        if (lines.Count == 0)
            throw new InvalidOperationException("No display blocks");
        var client = new Point(x, y);
        foreach (var line in lines)
        {
            var b = line.Block;
            var pt = origin.TranslatePoint(client, b);
            if (pt.Y < 0)
                return new[] { line.From, 1 };
            if (pt.Y >= b.ActualHeight)
                continue;
            var pointer = b.GetPositionFromPoint(pt, true);
            foreach (var p in line.Parts)
            {
                if (pointer.CompareTo(p.Inline.ElementStart) < 0 || pointer.CompareTo(p.Inline.ElementEnd) > 0)
                    continue;
                if (p.Widget != null)
                {
                    var r = WidgetBox(p.Widget);
                    bool after = (x > (r.Left + r.Right) / 2) == (b.FlowDirection == FlowDirection.LeftToRight);
                    return new[] { after ? p.To : p.From, after ? -1 : 1 };
                }
                var result = HitText(line, p, x, y);
                if (result != null)
                    return result;
                // Empty run: there is no glyph edge to resolve.
                return new[] { p.From, 1 };
            }
            return pointer.CompareTo(b.ContentStart) <= 0 ? new[] { line.From, 1 } : new[] { line.To, -1 };
        }
        return new[] { lines[lines.Count - 1].To, -1 };
    }
    public IEnumerable<Rect> Selection(int from, int to)
    {
        foreach (var line in lines)
            foreach (var p in line.Parts)
            {
                if (p.From >= to || p.To <= from)
                    continue;
                if (p.Widget != null)
                {
                    yield return WidgetBox(p.Widget);
                    continue;
                }
                for (int i = 0; i + 1 < p.Clusters.Length; i++)
                {
                    if (p.From + p.Clusters[i] >= to || p.From + p.Clusters[i + 1] <= from)
                        continue;
                    Rect r;
                    bool ltr;
                    Cluster(line, p, i, out r, out ltr);
                    yield return r;
                }
            }
    }
}
}
