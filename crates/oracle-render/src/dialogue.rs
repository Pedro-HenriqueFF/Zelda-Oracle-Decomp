//! Authentic GBC framed dialogue & item-get box state machine and Bank `1C` ROM font renderer.
//!
//! Zero system/TTF fonts: every character, symbol, choice cursor, and advance arrow is rasterized
//! directly from `oracle_rom::text::RomFont` into a crisp pixel-art RGBA8 buffer (`160 × 52` px).

use oracle_rom::text::{DecodedText, RomFont, TextColor, TextToken};

/// Native pixel width of the framed widescreen GBC dialogue box (26 chars × 8 px + 32 px margins).
pub const DIALOGUE_BOX_W: u32 = 240;
/// Native pixel height of the framed widescreen GBC dialogue box (2 lines of 8×16 glyphs + frame).
pub const DIALOGUE_BOX_H: u32 = 44;
/// Maximum characters per line inside the widescreen dialogue box (`26 × 8 = 208 px`).
const MAX_COLS: usize = 26;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellGlyph {
    Char(u8),
    Symbol(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DialogueCell {
    pub glyph: CellGlyph,
    pub color: TextColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChoiceMarker {
    pub line: usize,
    pub col: usize,
    pub option_index: u8,
}

#[derive(Debug, Clone, Default)]
pub struct DialoguePage {
    pub lines: Vec<Vec<DialogueCell>>,
    pub choices: Vec<ChoiceMarker>,
}

impl DialoguePage {
    pub fn total_chars(&self) -> usize {
        self.lines.iter().map(Vec::len).sum()
    }
}

/// Complete interactive dialogue box playback state (typewriter reveal, pagination, choice cursor).
#[derive(Debug, Clone, Default)]
pub struct DialogueState {
    pub active: bool,
    pub pages: Vec<DialoguePage>,
    pub current_page: usize,
    pub revealed_chars: usize,
    pub reveal_timer: u8,
    pub selected_choice: usize,
    pub blink_tick: u32,
    /// `0` = top, `1` = middle, `2` = bottom (default).
    pub box_position: u8,
    /// True for treasure / item-get banners (draws subtle golden frame highlight).
    pub item_get_mode: bool,
    /// Original ROM text ID `(group, index)` for F1 Dev Inspector display.
    pub text_id: (u8, u8),
}

impl DialogueState {
    /// Opens a decoded ROM text string in the framed dialogue box.
    pub fn open(&mut self, decoded: &DecodedText, item_get_mode: bool) {
        self.pages = paginate_decoded_text(decoded);
        // Detect authentic Capcom `0x08` shop/prompt choice lines (`"  OK No thanks"` or `"  Yes No"`)
        // when no explicit `0x0C 0x00..0x07` markers were emitted.
        for page in &mut self.pages {
            if page.choices.is_empty() {
                for (li, line) in page.lines.iter().enumerate() {
                    let s: String = line
                        .iter()
                        .map(|c| match c.glyph {
                            CellGlyph::Char(b) => b as char,
                            CellGlyph::Symbol(_) => ' ',
                        })
                        .collect();
                    if let (Some(ok_col), Some(no_col)) = (s.find("OK"), s.find("No")) {
                        page.choices.push(ChoiceMarker {
                            line: li,
                            col: ok_col,
                            option_index: 0,
                        });
                        page.choices.push(ChoiceMarker {
                            line: li,
                            col: no_col,
                            option_index: 1,
                        });
                        break;
                    } else if let (Some(yes_col), Some(no_col)) = (s.find("Yes"), s.find("No")) {
                        page.choices.push(ChoiceMarker {
                            line: li,
                            col: yes_col,
                            option_index: 0,
                        });
                        page.choices.push(ChoiceMarker {
                            line: li,
                            col: no_col,
                            option_index: 1,
                        });
                        break;
                    }
                }
            }
        }
        self.current_page = 0;
        self.revealed_chars = 0;
        self.reveal_timer = 0;
        self.selected_choice = 0;
        self.blink_tick = 0;
        self.item_get_mode = item_get_mode;
        self.text_id = (decoded.group, decoded.index);
        self.box_position = decoded
            .tokens
            .iter()
            .find_map(|t| match *t {
                TextToken::BoxPosition(p) => Some(p),
                _ => None,
            })
            .unwrap_or(2);
        self.active = !self.pages.is_empty();
    }

    pub fn close(&mut self) {
        self.active = false;
        self.pages.clear();
        self.current_page = 0;
        self.revealed_chars = 0;
    }

    pub fn current_page_ref(&self) -> Option<&DialoguePage> {
        if !self.active {
            return None;
        }
        self.pages.get(self.current_page)
    }

    pub fn is_page_complete(&self) -> bool {
        self.current_page_ref()
            .map(|p| self.revealed_chars >= p.total_chars())
            .unwrap_or(true)
    }

    pub fn has_more_pages(&self) -> bool {
        self.current_page + 1 < self.pages.len()
    }

    /// Advances the 60 Hz typewriter animation by 1 tick.
    /// Hold `fast_forward` (e.g. A/Space/Z) to reveal characters at 3× speed.
    pub fn tick(&mut self, fast_forward: bool) {
        if !self.active {
            return;
        }
        self.blink_tick = self.blink_tick.wrapping_add(1);
        let Some(page) = self.pages.get(self.current_page) else {
            self.active = false;
            return;
        };
        let total = page.total_chars();
        if self.revealed_chars >= total {
            return;
        }
        if fast_forward {
            self.revealed_chars = (self.revealed_chars + 2).min(total);
            self.reveal_timer = 0;
        } else if self.reveal_timer > 0 {
            self.reveal_timer -= 1;
        } else {
            self.revealed_chars = (self.revealed_chars + 1).min(total);
            self.reveal_timer = 1; // 30 chars/sec authentic GBC cadence
        }
    }

    /// Moves the choice cursor when the active page has selectable options (`0x0C 0x00..=0x07`).
    pub fn move_choice(&mut self, delta: i32) {
        let Some(page) = self.current_page_ref() else {
            return;
        };
        let count = page.choices.len();
        if count == 0 {
            return;
        }
        let next = (self.selected_choice as i32 + delta).rem_euclid(count as i32);
        self.selected_choice = next as usize;
    }

    /// Handles A/Enter/Space press:
    /// - If the current page is still typing, reveals the rest of the page immediately.
    /// - Otherwise advances to the next page, or closes the dialogue box and returns `Some(choice)`.
    pub fn confirm(&mut self) -> Option<usize> {
        if !self.active {
            return None;
        }
        let total = self.current_page_ref().map_or(0, DialoguePage::total_chars);
        if self.revealed_chars < total {
            self.revealed_chars = total;
            return None;
        }
        if self.current_page + 1 < self.pages.len() {
            self.current_page += 1;
            self.revealed_chars = 0;
            self.reveal_timer = 0;
            self.selected_choice = 0;
            None
        } else {
            let chosen = self.selected_choice;
            self.close();
            Some(chosen)
        }
    }

    /// Renders the active framed GBC dialogue box into a `160 × 52` RGBA8 pixel buffer using ONLY
    /// the authentic Bank `1C` ROM font (`RomFont`).
    pub fn render_rgba(&self, font: &RomFont) -> (u32, u32, Vec<u8>) {
        let w = DIALOGUE_BOX_W as usize;
        let h = DIALOGUE_BOX_H as usize;
        let mut rgba = vec![0u8; w * h * 4];

        let bg = [10u8, 12, 20, 242];
        let outer_border = if self.item_get_mode {
            [248, 208, 72, 255]
        } else {
            [240, 240, 232, 255]
        };
        let inner_border = if self.item_get_mode {
            [168, 112, 32, 255]
        } else {
            [72, 88, 128, 255]
        };
        let shadow = [4, 4, 8, 255];

        // 1. Classic rounded-corner GBC dialogue frame
        for y in 0..h {
            for x in 0..w {
                let corner = (x == 0 || x == w - 1) && (y == 0 || y == h - 1);
                if corner {
                    continue;
                }
                let is_outer = x == 0 || x == w - 1 || y == 0 || y == h - 1;
                let is_inner = (x == 2 || x == w - 3) && (2..h - 2).contains(&y)
                    || (y == 2 || y == h - 3) && (2..w - 2).contains(&x);
                let color = if is_outer {
                    outer_border
                } else if is_inner {
                    inner_border
                } else {
                    bg
                };
                put_px(&mut rgba, w, x, y, color);
            }
        }

        let Some(page) = self.current_page_ref() else {
            return (DIALOGUE_BOX_W, DIALOGUE_BOX_H, rgba);
        };

        // 2. Render revealed Bank 1C 8×16 glyphs (2 lines, up to 26 chars/line).
        // Bank 1C glyphs carry 5 blank top rows (ink on rows 5..=14), so `origin_y = 4` (2 lines)
        // or `origin_y = 12` (1 line) gives exact symmetric vertical margins inside the inner border.
        let origin_x = 16usize;
        let origin_y = if page.lines.len() <= 1 { 12usize } else { 4usize };
        let line_step = 16usize;
        let mut remaining = self.revealed_chars;

        for (line_idx, line) in page.lines.iter().take(2).enumerate() {
            let py = origin_y + line_idx * line_step;
            for (col_idx, cell) in line.iter().take(MAX_COLS).enumerate() {
                if remaining == 0 {
                    break;
                }
                remaining -= 1;
                let px = origin_x + col_idx * RomFont::GLYPH_W;
                let fg = cell.color.rgba();
                for gy in 0..RomFont::GLYPH_H {
                    for gx in 0..RomFont::GLYPH_W {
                        let lit = match cell.glyph {
                            CellGlyph::Char(ch) => font.glyph_pixel(ch, gx, gy),
                            CellGlyph::Symbol(sym) => font.symbol_pixel(sym, gx, gy),
                        };
                        if lit {
                            put_px(&mut rgba, w, px + gx + 1, py + gy + 1, shadow);
                            put_px(&mut rgba, w, px + gx, py + gy, fg);
                        }
                    }
                }
            }
        }

        // 3. Choice cursor (`►`) when page is revealed and has choices
        if self.is_page_complete() && !page.choices.is_empty() {
            let idx = self.selected_choice.min(page.choices.len() - 1);
            let marker = page.choices[idx];
            let cx = origin_x + marker.col.saturating_sub(1) * RomFont::GLYPH_W + 2;
            let cy = origin_y + marker.line * line_step + 4;
            let cursor_col = if (self.blink_tick / 12).is_multiple_of(2) {
                [248, 216, 64, 255]
            } else {
                [248, 120, 64, 255]
            };
            draw_right_triangle(&mut rgba, w, cx, cy, cursor_col);
        }

        // 4. Blinking advance triangle (`▼`) at bottom-right when page is complete
        if self.is_page_complete() && (self.blink_tick / 16).is_multiple_of(2) {
            let ax = w - 12;
            let ay = h - 9;
            let arrow_col = if self.has_more_pages() {
                [248, 216, 64, 255]
            } else {
                [240, 240, 232, 255]
            };
            draw_down_triangle(&mut rgba, w, ax, ay, arrow_col);
        }

        (DIALOGUE_BOX_W, DIALOGUE_BOX_H, rgba)
    }
}

/// Paginates decoded ROM text tokens into sleek 2-line × 26-column widescreen pages.
///
/// For standard prose (no choice markers), reflows GBC's 16-column hard line wraps into clean
/// 26-column word-wrapped lines while preserving explicit `Pause` breaks and structured lines
/// (signpost arrows, indented labels, symbols).
pub fn paginate_decoded_text(decoded: &DecodedText) -> Vec<DialoguePage> {
    if decoded.has_choices {
        return paginate_raw_lines(decoded);
    }

    // First split into raw ROM lines separated by `Newline` or `Pause`.
    let mut blocks: Vec<Vec<Vec<DialogueCell>>> = Vec::new();
    let mut cur_block: Vec<Vec<DialogueCell>> = Vec::new();
    let mut cur_line: Vec<DialogueCell> = Vec::new();
    let mut color = TextColor::White;

    for &tok in &decoded.tokens {
        match tok {
            TextToken::Color(c) => color = c,
            TextToken::Char(ch) => cur_line.push(DialogueCell {
                glyph: CellGlyph::Char(ch),
                color,
            }),
            TextToken::Symbol(sym) => cur_line.push(DialogueCell {
                glyph: CellGlyph::Symbol(sym),
                color,
            }),
            TextToken::Icon2bpp(_) => cur_line.push(DialogueCell {
                glyph: CellGlyph::Char(b' '),
                color,
            }),
            TextToken::Newline => {
                cur_block.push(std::mem::take(&mut cur_line));
            }
            TextToken::Pause => {
                if !cur_line.is_empty() {
                    cur_block.push(std::mem::take(&mut cur_line));
                }
                if !cur_block.is_empty() {
                    blocks.push(std::mem::take(&mut cur_block));
                }
            }
            TextToken::ChoiceOption(_)
            | TextToken::Sfx(_)
            | TextToken::WaitFrames(_)
            | TextToken::BoxPosition(_) => {}
        }
    }
    if !cur_line.is_empty() {
        cur_block.push(cur_line);
    }
    if !cur_block.is_empty() {
        blocks.push(cur_block);
    }

    let is_structured_line = |line: &[DialogueCell]| -> bool {
        match line.first().map(|c| c.glyph) {
            Some(CellGlyph::Symbol(_)) => true,
            Some(CellGlyph::Char(b)) => b == b' ' || (0x10..=0x1F).contains(&b),
            None => true,
        }
    };

    let mut pages = Vec::new();
    for block in blocks {
        // Group consecutive prose lines into word-wrapped 26-col lines; keep structured lines intact.
        let mut wrapped_lines: Vec<Vec<DialogueCell>> = Vec::new();
        let mut prose_buf: Vec<DialogueCell> = Vec::new();

        let flush_prose = |buf: &mut Vec<DialogueCell>, out: &mut Vec<Vec<DialogueCell>>| {
            if buf.is_empty() {
                return;
            }
            let cells = std::mem::take(buf);
            // Split into words separated by space cells
            let mut cur: Vec<DialogueCell> = Vec::new();
            let mut i = 0;
            while i < cells.len() {
                // Skip leading spaces at start of a wrapped line
                while i < cells.len()
                    && cur.is_empty()
                    && matches!(cells[i].glyph, CellGlyph::Char(b' '))
                {
                    i += 1;
                }
                if i >= cells.len() {
                    break;
                }
                let start = i;
                while i < cells.len() && !matches!(cells[i].glyph, CellGlyph::Char(b' ')) {
                    i += 1;
                }
                let word = &cells[start..i];
                let need_space = usize::from(!cur.is_empty());
                if !cur.is_empty() && cur.len() + need_space + word.len() > MAX_COLS {
                    out.push(std::mem::take(&mut cur));
                }
                if !cur.is_empty() {
                    cur.push(DialogueCell {
                        glyph: CellGlyph::Char(b' '),
                        color: word[0].color,
                    });
                }
                for &c in word {
                    if cur.len() >= MAX_COLS {
                        out.push(std::mem::take(&mut cur));
                    }
                    cur.push(c);
                }
                // Consume single separator space
                if i < cells.len() && matches!(cells[i].glyph, CellGlyph::Char(b' ')) {
                    i += 1;
                }
            }
            if !cur.is_empty() {
                out.push(cur);
            }
        };

        for line in block {
            if is_structured_line(&line) {
                flush_prose(&mut prose_buf, &mut wrapped_lines);
                // Keep structured line (e.g. `↑ Mayor Ruul's` or `↓ Rolling Ridge`) on its own line
                let trimmed = line.into_iter().take(MAX_COLS).collect();
                wrapped_lines.push(trimmed);
            } else {
                if !prose_buf.is_empty()
                    && !matches!(prose_buf.last().map(|c| c.glyph), Some(CellGlyph::Char(b' ')))
                {
                    let c = prose_buf.last().map_or(TextColor::White, |cell| cell.color);
                    prose_buf.push(DialogueCell {
                        glyph: CellGlyph::Char(b' '),
                        color: c,
                    });
                }
                prose_buf.extend(line);
            }
        }
        flush_prose(&mut prose_buf, &mut wrapped_lines);

        for chunk in wrapped_lines.chunks(2) {
            pages.push(DialoguePage {
                lines: chunk.to_vec(),
                choices: Vec::new(),
            });
        }
    }
    pages
}

fn paginate_raw_lines(decoded: &DecodedText) -> Vec<DialoguePage> {
    let mut pages = Vec::new();
    let mut cur_page = DialoguePage::default();
    let mut cur_line: Vec<DialogueCell> = Vec::new();
    let mut color = TextColor::White;

    let flush_line = |cur_page: &mut DialoguePage,
                      cur_line: &mut Vec<DialogueCell>,
                      pages: &mut Vec<DialoguePage>| {
        cur_page.lines.push(std::mem::take(cur_line));
        if cur_page.lines.len() >= 2 {
            pages.push(std::mem::take(cur_page));
        }
    };

    for &tok in &decoded.tokens {
        match tok {
            TextToken::Color(c) => color = c,
            TextToken::Char(ch) => {
                if cur_line.len() >= MAX_COLS {
                    flush_line(&mut cur_page, &mut cur_line, &mut pages);
                }
                cur_line.push(DialogueCell {
                    glyph: CellGlyph::Char(ch),
                    color,
                });
            }
            TextToken::Symbol(sym) => {
                if cur_line.len() >= MAX_COLS {
                    flush_line(&mut cur_page, &mut cur_line, &mut pages);
                }
                cur_line.push(DialogueCell {
                    glyph: CellGlyph::Symbol(sym),
                    color,
                });
            }
            TextToken::Icon2bpp(_) => {
                if cur_line.len() < MAX_COLS {
                    cur_line.push(DialogueCell {
                        glyph: CellGlyph::Char(b' '),
                        color,
                    });
                }
            }
            TextToken::ChoiceOption(opt) => {
                let line_idx = cur_page.lines.len();
                let col_idx = cur_line.len();
                cur_page.choices.push(ChoiceMarker {
                    line: line_idx,
                    col: col_idx,
                    option_index: opt,
                });
            }
            TextToken::Newline => {
                flush_line(&mut cur_page, &mut cur_line, &mut pages);
            }
            TextToken::Pause => {
                if !cur_line.is_empty() {
                    cur_page.lines.push(std::mem::take(&mut cur_line));
                }
                if !cur_page.lines.is_empty() {
                    pages.push(std::mem::take(&mut cur_page));
                }
            }
            TextToken::Sfx(_) | TextToken::WaitFrames(_) | TextToken::BoxPosition(_) => {}
        }
    }

    if !cur_line.is_empty() {
        cur_page.lines.push(cur_line);
    }
    if !cur_page.lines.is_empty() {
        pages.push(cur_page);
    }
    pages
}

#[inline]
fn put_px(rgba: &mut [u8], w: usize, x: usize, y: usize, color: [u8; 4]) {
    let h = rgba.len() / (w * 4);
    if x < w && y < h {
        let off = (y * w + x) * 4;
        rgba[off..off + 4].copy_from_slice(&color);
    }
}

fn draw_down_triangle(rgba: &mut [u8], w: usize, x: usize, y: usize, color: [u8; 4]) {
    for row in 0..4usize {
        for col in row..(7 - row) {
            put_px(rgba, w, x + col, y + row, color);
        }
    }
}

fn draw_right_triangle(rgba: &mut [u8], w: usize, x: usize, y: usize, color: [u8; 4]) {
    for col in 0..4usize {
        for row in col..(7 - col) {
            put_px(rgba, w, x + col, y + row, color);
        }
    }
}
