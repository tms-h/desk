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


def render_chart(
    width: int,
    height: int,
    prices: list[float],
    volumes: list[float],
    times: list[datetime],
    tf: str,
    ref_line: float | None,
) -> Text:
    """Render a braille area chart with right-hand price axis, volume and time axis."""
    axis_w = 10
    vol_rows = 3 if height >= 16 else 2
    pw = max(10, width - axis_w)
    ph = max(4, height - vol_rows - 2)  # -1 time axis, -1 gap above volume

    up = prices[-1] >= prices[0]
    line_col = P.UP if up else P.DOWN
    fill_top = P.UP_FILL if up else P.DOWN_FILL

    lo, hi = min(prices), max(prices)
    if ref_line is not None:
        lo, hi = min(lo, ref_line), max(hi, ref_line)
    pad = (hi - lo) * 0.08 or hi * 0.01
    lo, hi = lo - pad, hi + pad

    sub_w, sub_h = pw * 2, ph * 4
    ys = _resample(prices, sub_w)

    def to_sub(v: float) -> int:
        return int(round((hi - v) / (hi - lo) * (sub_h - 1)))

    sy = [to_sub(v) for v in ys]
    grid = [[0] * pw for _ in range(ph)]
    top_row = [ph] * pw  # first row (cell) touched by the line in each column
    for x in range(sub_w):
        y0 = sy[x]
        y1 = sy[x - 1] if x > 0 else y0
        a, b = sorted((y0, y1))
        if b - a > 1:  # connect steep moves without doubling
            a = a + 1 if y0 > y1 else a
            b = b - 1 if y0 < y1 else b
        for y in range(a, b + 1):
            r, c = divmod(y, 4)
            grid[r][x // 2] |= _DOT[c][x % 2]
        cell = x // 2
        top_row[cell] = min(top_row[cell], y0 // 4)

    # price axis ticks
    ticks = _nice_ticks(lo, hi, max(2, ph // 4))
    tick_rows = {}
    for t in ticks:
        r = to_sub(t) // 4
        if 0 <= r < ph:
            tick_rows[r] = t
    last_row = to_sub(prices[-1]) // 4
    ref_row = to_sub(ref_line) // 4 if ref_line is not None else None

    bg = P.PANEL
    out = Text(no_wrap=True, overflow="crop")
    grid_style = Style(color=P.GRID)
    for r in range(ph):
        row = Text()
        for c in range(pw):
            bits = grid[r][c]
            below = r > top_row[c]
            fill = None
            if below:
                depth = (r - top_row[c]) / max(1, ph - top_row[c])
                fill = _lerp_hex(fill_top, bg, min(1.0, 0.15 + depth * 1.1))
            if bits:
                row.append(chr(0x2800 + bits), Style(color=line_col, bgcolor=fill))
            elif r == ref_row:
                row.append("╌" if c % 2 == 0 else " ", Style(color=P.DIM, bgcolor=fill))
            elif r in tick_rows and c % 4 == 0:
                row.append("·", Style(color=P.GRID, bgcolor=fill))
            else:
                row.append(" ", Style(bgcolor=fill) if fill else grid_style)
        # axis
        if r == last_row:
            label = f" {_price_fmt(prices[-1], hi, hi - lo):>{axis_w - 2}} "
            row.append("◀", Style(color=line_col))
            row.append(label[: axis_w - 1], Style(color=P.BG, bgcolor=line_col, bold=True))
        elif r in tick_rows and abs(r - last_row) > 0:
            row.append("┤ ", Style(color=P.GRID))
            row.append(f"{_price_fmt(tick_rows[r], hi, hi - lo):>{axis_w - 2}}", Style(color=P.MUTED))
        elif r == ref_row:
            row.append("┤ ", Style(color=P.GRID))
            row.append(f"{'prev':>{axis_w - 2}}", Style(color=P.DIM))
        else:
            row.append("│", Style(color=P.GRID))
            row.append(" " * (axis_w - 1))
        out.append_text(row)
        out.append("\n")

    # gap line
    out.append(" " * pw + "│" + "\n", Style(color=P.GRID))

    # volume bars
    vb = _bucket(volumes, pw)
    vmax = max(vb) or 1
    for vr in range(vol_rows):
        row = Text()
        level_top = (vol_rows - vr) * 8
        for c in range(pw):
            h = vb[c] / vmax * vol_rows * 8
            k = int(max(0, min(8, h - (level_top - 8))))
            row.append(_EIGHTHS[k], Style(color=P.VOL))
        row.append("│", Style(color=P.GRID))
        if vr == 0:
            row.append(" vol", Style(color=P.DIM))
        out.append_text(row)
        out.append("\n")

    # time axis
    labels = _time_labels(times, tf, pw)
    axis = [" "] * pw
    for pos, lab in labels:
        if pos + len(lab) <= pw and all(ch == " " for ch in axis[max(0, pos - 1) : pos + len(lab) + 1]):
            axis[pos : pos + len(lab)] = list(lab)
    out.append("".join(axis), Style(color=P.MUTED))
    out.append("└" + "─" * (axis_w - 1), Style(color=P.GRID))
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
