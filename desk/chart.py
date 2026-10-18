"""High-res braille price chart rendered to Rich Text."""

from __future__ import annotations

import math
from datetime import datetime

from rich.style import Style
from rich.text import Text

from . import palette as P

_DOT = ((0x01, 0x08), (0x02, 0x10), (0x04, 0x20), (0x40, 0x80))  # [row][col]
_EIGHTHS = " ▁▂▃▄▅▆▇█"


def _lerp_hex(a: str, b: str, t: float) -> str:
    a, b = a.lstrip("#"), b.lstrip("#")
    ca = [int(a[i : i + 2], 16) for i in (0, 2, 4)]
    cb = [int(b[i : i + 2], 16) for i in (0, 2, 4)]
    return "#" + "".join(f"{round(x + (y - x) * t):02x}" for x, y in zip(ca, cb))


def _nice_ticks(lo: float, hi: float, n: int) -> list[float]:
    span = hi - lo
    if span <= 0:
        return [lo]
    raw = span / max(1, n)
    mag = 10 ** math.floor(math.log10(raw))
    step = min((m * mag for m in (1, 2, 2.5, 5, 10) if m * mag >= raw), default=raw)
    first = math.ceil(lo / step) * step
    out = []
    v = first
    while v <= hi + 1e-9:
        out.append(v)
        v += step
    return out


def _resample(xs: list[float], m: int) -> list[float]:
    n = len(xs)
    if m <= 1:
        return [xs[-1]]
    out = []
    for i in range(m):
        f = i * (n - 1) / (m - 1)
        j = int(f)
        k = min(j + 1, n - 1)
        out.append(xs[j] + (xs[k] - xs[j]) * (f - j))
    return out


def _bucket(xs: list[float], m: int) -> list[float]:
    n = len(xs)
    out = []
    for i in range(m):
        a = i * n // m
        b = max(a + 1, (i + 1) * n // m)
        out.append(sum(xs[a:b]))
    return out


def _price_fmt(v: float, ref: float, span: float = 1.0) -> str:
    if ref >= 10_000 or span >= 50:
        return f"{v:,.0f}"
    if span < 0.05:
        return f"{v:,.4f}"
    if span < 1:
        return f"{v:,.3f}"
    return f"{v:,.2f}"


class _Row:
    """Builds one line, merging adjacent cells that share a style into a single span."""

    __slots__ = ("text", "buf", "style")

    def __init__(self) -> None:
        self.text = Text()
        self.buf: list[str] = []
        self.style: Style | None = None

    def add(self, s: str, style: Style) -> None:
        if style is not self.style:
            self.flush()
            self.style = style
        self.buf.append(s)

    def flush(self) -> Text:
        if self.buf:
            self.text.append("".join(self.buf), self.style)
            self.buf = []
        return self.text


_STYLE_CACHE: dict[tuple, Style] = {}


def _st(color: str | None = None, bg: str | None = None, bold: bool = False) -> Style:
    key = (color, bg, bold)
    st = _STYLE_CACHE.get(key)
    if st is None:
        st = _STYLE_CACHE[key] = Style(color=color, bgcolor=bg, bold=bold)
    return st


FILL_LEVELS = 6
LINE_W = 3  # minimum line thickness, eighths of a cell


def render_chart(
    width: int,
    height: int,
    prices: list[float],
    volumes: list[float],
    times: list[datetime],
    tf: str,
    ref_line: float | None,
    ref_label: str = "prev",
) -> Text:
    """Area chart: a thin, connected eighth-block line over a dim fill that fades by row.

    Cells are merged into runs of identical style, so a frame is a few spans per row
    rather than one per cell (this is what keeps big terminals responsive)."""
    axis_w = 10
    vol_rows = 3 if height >= 16 else 2 if height >= 10 else 0
    if not any(volumes or ()):  # expressions, FX, indices without volume: give the rows to price
        vol_rows = 0
    pw = max(10, width - axis_w)
    ph = max(3, height - vol_rows - (2 if vol_rows else 1))

    up = prices[-1] >= prices[0]
    line_col = P.UP if up else P.DOWN
    fill_top = P.UP_FILL if up else P.DOWN_FILL
    bg = P.PANEL
    fills = [_lerp_hex(fill_top, bg, 0.1 + 0.6 * k / (FILL_LEVELS - 1)) for k in range(FILL_LEVELS)]

    lo, hi = min(prices), max(prices)
    if ref_line is not None:
        lo, hi = min(lo, ref_line), max(hi, ref_line)
    pad = (hi - lo) * 0.08 or abs(hi) * 0.01 or 1.0
    lo, hi = lo - pad, hi + pad
    span = hi - lo

    sub_h = ph * 8
    ys = _resample(prices, pw)

    def to_sub(v: float) -> int:  # 0 = bottom, sub_h = top, in eighths of a cell
        return max(1, min(sub_h, int(round((v - lo) / span * sub_h))))

    heights = [to_sub(v) for v in ys]
    # The line in column c runs from its own top down to the lower of its neighbours' tops,
    # so steep moves join up instead of leaving gaps; at least LINE_W eighths thick.
    bottoms = []
    for c, hgt in enumerate(heights):
        nb = min(heights[max(0, c - 1)], heights[min(pw - 1, c + 1)])
        bottoms.append(max(0, min(hgt - LINE_W, nb)))

    ticks = _nice_ticks(lo, hi, max(2, ph // 4))
    tick_rows: dict[int, float] = {}
    for t in ticks:
        r = ph - 1 - min(ph - 1, int((t - lo) / span * ph))
        tick_rows[r] = t
    last_row = ph - 1 - min(ph - 1, int((prices[-1] - lo) / span * ph))
    ref_row = ph - 1 - min(ph - 1, int((ref_line - lo) / span * ph)) if ref_line is not None else None

    s_grid, s_dim, s_muted = _st(P.GRID), _st(P.DIM), _st(P.MUTED)
    s_line, s_line_full = _st(line_col), _st(None, line_col)
    s_blank = _st()
    out = Text(no_wrap=True, overflow="crop")
    for r in range(ph):
        cell_bottom = (ph - 1 - r) * 8  # eighths below this cell
        fill = fills[min(FILL_LEVELS - 1, r * FILL_LEVELS // ph)]  # fade by row: same colour across a row
        s_fill = _st(None, fill)
        row = _Row()
        for c in range(pw):
            top, bot = heights[c], bottoms[c]  # the line spans [bot, top] in eighths from the bottom
            k_top = top - cell_bottom  # how much of this cell is at or under the line top (0..8+)
            if k_top <= 0:  # above the line
                if r == ref_row:
                    row.add("╌" if c % 2 == 0 else " ", s_dim)
                elif r in tick_rows and c % 4 == 0:
                    row.add("·", s_grid)
                else:
                    row.add(" ", s_blank)
            elif cell_bottom + 8 <= bot:  # under the line: dim fill
                row.add(" ", s_fill)
            elif k_top < 8:  # line top is inside this cell: bright lower part, blank above
                row.add(_EIGHTHS[k_top], s_line)
            elif bot > cell_bottom:  # line bottom is inside: fill below, bright above
                row.add(_EIGHTHS[bot - cell_bottom], _st(fill, line_col))
            else:  # cell entirely on the line
                row.add(" ", s_line_full)
        line = row.flush()
        if r == last_row:
            line.append("◀", _st(line_col))
            line.append(f" {_price_fmt(prices[-1], hi, span):>{axis_w - 2}}"[: axis_w - 1], _st(P.BG, line_col, True))
        elif r in tick_rows:
            line.append("┤ ", s_grid)
            line.append(f"{_price_fmt(tick_rows[r], hi, span):>{axis_w - 2}}", s_muted)
        elif r == ref_row:
            line.append("┤ ", s_grid)
            line.append(f"{ref_label:>{axis_w - 2}}", s_dim)
        else:
            line.append("│" + " " * (axis_w - 1), s_grid)
        out.append_text(line)
        out.append("\n")

    if vol_rows:
        out.append(" " * pw + "│\n", s_grid)
        vb = _bucket(volumes, pw)
        vmax = max(vb) or 1
        s_vol = _st(P.VOL)
        for vr in range(vol_rows):
            level_top = (vol_rows - vr) * 8
            bars = "".join(_EIGHTHS[int(max(0, min(8, v / vmax * vol_rows * 8 - (level_top - 8))))] for v in vb)
            out.append(bars, s_vol)
            out.append("│", s_grid)
            if vr == 0:
                out.append(" vol", s_dim)
            out.append("\n")

    labels = _time_labels(times, tf, pw)
    axis = [" "] * pw
    for pos, lab in labels:
        if pos + len(lab) <= pw and all(ch == " " for ch in axis[max(0, pos - 1) : pos + len(lab) + 1]):
            axis[pos : pos + len(lab)] = list(lab)
    out.append("".join(axis), s_muted)
    out.append("└" + "─" * (axis_w - 1), s_grid)
    return out


def _time_labels(times: list[datetime], tf: str, pw: int) -> list[tuple[int, str]]:
    n = len(times)
    if n == 0:
        return []
    out = []
    prev_key = None
    for i, t in enumerate(times):
        if tf == "1D":
            key = t.hour if t.minute == 0 or i == 0 else None
            lab = t.strftime("%H:%M")
        elif tf == "5D":
            key = t.date()
            lab = t.strftime("%a %d")
        elif tf == "1M":
            key = t.isocalendar()[1]
            lab = t.strftime("%d %b")
        else:
            key = (t.year, t.month) if tf == "1Y" else (t.year, t.month)
            lab = t.strftime("%b") if t.month != 1 else t.strftime("%Y")
        if key is not None and key != prev_key:
            out.append((int(i * (pw - 1) / max(1, n - 1)), lab))
            prev_key = key
    if tf == "6M":
        return out
    return out


def line_chart(width: int, height: int, series: list[tuple[list[float | None], str, bool]],
               y_fmt=lambda v: f"{v:.1f}", x_labels: list[tuple[int, str]] | None = None,
               n_points: int | None = None, y_floor: float | None = None) -> Text:
    """Several lines on one chart at half-cell vertical resolution (▀/▄ with fg/bg colours).

    series: (values aligned to the same x points, colour, markers). Markers draw ● at each point
    instead of a line (for sparse data like a few recorded days). x_labels: (point index, text)."""
    axis_w = 9
    pw = max(10, width - axis_w)
    ph = max(3, height - 1)
    n = n_points or max((len(v) for v, _, _ in series), default=0)
    vals = [x for v, _, _ in series for x in v if x is not None]
    out = Text(no_wrap=True, overflow="crop")
    if n < 1 or not vals:
        out.append("  no data", _st(P.DIM))
        return out
    lo, hi = min(vals), max(vals)
    if y_floor is not None:
        lo = min(lo, y_floor)
    pad = (hi - lo) * 0.08 or abs(hi) * 0.05 or 1.0
    lo, hi = lo - pad, hi + pad
    py = ph * 2  # pixel rows

    def col_of(i: int) -> int:
        return 0 if n <= 1 else round(i * (pw - 1) / (n - 1))

    def pix(v: float) -> int:  # 0 = top pixel
        return max(0, min(py - 1, py - 1 - int(round((v - lo) / (hi - lo) * (py - 1)))))

    buf: dict[tuple[int, int], str] = {}
    marks: dict[tuple[int, int], str] = {}
    for values, colour, markers in series:
        prev: tuple[int, int] | None = None
        cols: dict[int, list[int]] = {}
        for i, v in enumerate(values):
            if v is None:
                prev = None
                continue
            c, p = col_of(i), pix(v)
            if markers:
                marks[(c, p // 2)] = colour
                continue
            cols.setdefault(c, []).append(p)
            if prev is not None:  # join to the previous point: fill columns in between
                pc, pp = prev
                for cc in range(pc + 1, c):
                    t = (cc - pc) / (c - pc)
                    cols.setdefault(cc, []).append(round(pp + (p - pp) * t))
            prev = (c, p)
        for c, ps in cols.items():
            # vertical run so steep moves stay connected to the next column
            nxt = cols.get(c + 1)
            lo_p, hi_p = min(ps), max(ps)
            if nxt:  # reach the neighbour's nearest pixel: no gaps on steep moves
                lo_p, hi_p = min(lo_p, max(nxt)), max(hi_p, min(nxt))
            for p in range(lo_p, hi_p + 1):
                buf[(c, p)] = colour

    ticks = _nice_ticks(lo, hi, max(2, ph // 3))
    tick_rows = {}
    for t in ticks:
        tick_rows[pix(t) // 2] = t
    for r in range(ph):
        row = _Row()
        for c in range(pw):
            if (c, r) in marks:
                row.add("●", _st(marks[(c, r)]))
                continue
            a, b = buf.get((c, 2 * r)), buf.get((c, 2 * r + 1))
            if a and b:
                row.add("▀" if a != b else "█", _st(a, b if a != b else None))
            elif a:
                row.add("▀", _st(a))
            elif b:
                row.add("▄", _st(b))
            elif r in tick_rows and c % 4 == 0:
                row.add("·", _st(P.GRID))
            else:
                row.add(" ", _st())
        line = row.flush()
        if r in tick_rows:
            line.append("┤ ", _st(P.GRID))
            line.append(f"{y_fmt(tick_rows[r]):>{axis_w - 2}}", _st(P.MUTED))
        else:
            line.append("│", _st(P.GRID))
        out.append_text(line)
        out.append("\n")
    axis = [" "] * pw
    for i, lab in x_labels or []:
        pos = min(pw - len(lab), max(0, col_of(i) - len(lab) // 2))
        if all(ch == " " for ch in axis[max(0, pos - 1): pos + len(lab) + 1]):
            axis[pos: pos + len(lab)] = list(lab)
    out.append("".join(axis), _st(P.MUTED))
    out.append("└" + "─" * (axis_w - 1), _st(P.GRID))
    return out
