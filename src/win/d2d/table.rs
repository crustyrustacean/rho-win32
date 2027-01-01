//! All coordinates are relative to the table; scrolling never invalidates a layout.
use super::*;
use app::markdown::{Align, RichText};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_TRAILING,
};

const X_PAD: f32 = 8.0;
const Y_PAD: f32 = 5.0;

pub(super) struct Table {
    rows: Vec<Band>,
    pub(super) height: f32,
}
struct Band {
    top: f32,
    bottom: f32,
    cells: Vec<Cell>,
}
struct Cell {
    layout: IDWriteTextLayout,
    start: u32,
    len: u32,
    left: f32,
    right: f32,
}
impl Cell {
    fn origin_x(&self) -> f32 {
        self.left + X_PAD.min((self.right - self.left) / 4.0)
    }
}

impl Table {
    pub(super) fn build(
        factory: &IDWriteFactory,
        format: &IDWriteTextFormat,
        align: &[Align],
        rows: &[Vec<RichText>],
        width: f32,
    ) -> Result<Self> {
        let mut natural = vec![0.0_f32; align.len()];
        let mut bands = Vec::with_capacity(rows.len());
        let mut start = 0;
        for (i, row) in rows.iter().enumerate() {
            let mut cells = Vec::with_capacity(row.len());
            for (source, max) in row.iter().zip(&mut natural) {
                let layout = build_styled_layout(
                    factory,
                    format,
                    &source.text,
                    &source.spans,
                    app::layout::Style::Response,
                    f32::MAX,
                )?;
                let len = source.text.encode_utf16().count() as u32;
                if i == 0 && len > 0 {
                    // SAFETY: live layout and range covering its UTF-16 buffer.
                    unsafe {
                        layout.SetFontWeight(
                            DWRITE_FONT_WEIGHT_BOLD,
                            DWRITE_TEXT_RANGE {
                                startPosition: 0,
                                length: len,
                            },
                        )
                    }?;
                }
                *max = max.max(label_width(Some(&layout))?.ceil() + 2.0 * X_PAD);
                cells.push(Cell {
                    layout,
                    start,
                    len,
                    left: 0.0,
                    right: 0.0,
                });
                // One tab between cells or one LF between bands.
                start += len + 1;
            }
            bands.push(Band {
                cells,
                top: 0.0,
                bottom: 0.0,
            });
        }
        // Reflow the very same styled layouts at their final widths.
        let widths = app::layout::table_widths(&natural, width);
        let mut height = 0.0;
        for band in &mut bands {
            band.top = height;
            let mut x = 0.0;
            let mut tallest = 0.0_f32;
            for ((cell, &w), alignment) in band.cells.iter_mut().zip(&widths).zip(align) {
                cell.left = x;
                x += w;
                cell.right = x;
                let mut metrics = DWRITE_TEXT_METRICS::default();
                // SAFETY: the layout is live and metrics is a local out-parameter.
                unsafe {
                    cell.layout
                        .SetMaxWidth((w - 2.0 * X_PAD).max(w / 2.0).max(1.0))?;
                    match alignment {
                        Align::Left => (),
                        Align::Center => {
                            cell.layout.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?
                        }
                        Align::Right => cell
                            .layout
                            .SetTextAlignment(DWRITE_TEXT_ALIGNMENT_TRAILING)?,
                    }
                    cell.layout.GetMetrics(&mut metrics)?;
                }
                tallest = tallest.max(metrics.height);
            }
            height += tallest + 2.0 * Y_PAD;
            band.bottom = height;
        }
        Ok(Self {
            rows: bands,
            height,
        })
    }

    pub(super) fn hit(&self, x: f32, y: f32) -> Option<(&IDWriteTextLayout, u32, f32, f32)> {
        let band = self
            .rows
            .get(self.rows.partition_point(|b| b.bottom <= y))?;
        let cell = band
            .cells
            .iter()
            .find(|c| x < c.right)
            .or_else(|| band.cells.last())?;
        Some((
            &cell.layout,
            cell.start,
            x - cell.origin_x(),
            y - band.top - Y_PAD,
        ))
    }

    pub(super) fn draw(
        &self,
        target: &mut Target,
        r: D2D_RECT_F,
        palette: &app::layout::Palette,
        ranges: &[(u32, u32)],
        cull: Option<(f32, f32)>,
    ) {
        let ink = color(palette.ink(app::layout::Style::Response));
        // SAFETY: live brushes and render target; clips are balanced and every
        // cell retains its layout for the duration of this paint.
        unsafe {
            for (i, band) in self.rows.iter().enumerate() {
                let top = r.top + band.top;
                let bottom = r.top + band.bottom;
                if cull.is_some_and(|(a, z)| bottom < a || top > z) {
                    continue;
                }
                let strip = D2D_RECT_F { top, bottom, ..r };
                if i % 2 == 0 {
                    target.fill.SetColor(&D2D1_COLOR_F {
                        a: if i == 0 { 0.09 } else { 0.04 },
                        ..ink
                    });
                    target.rt.FillRectangle(&strip, &target.fill);
                }
                for cell in &band.cells {
                    let left = r.left + cell.left;
                    let clip = D2D_RECT_F {
                        left,
                        right: r.left + cell.right,
                        ..strip
                    };
                    if cell.left > 0.0 {
                        target.fill.SetColor(&color(palette.divider));
                        target.rt.FillRectangle(
                            &D2D_RECT_F {
                                right: left + 1.0,
                                ..clip
                            },
                            &target.fill,
                        );
                    }
                    target
                        .rt
                        .PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED);
                    target.row_ink.SetColor(&ink);
                    let local = ranges.iter().filter_map(|&(a, z)| {
                        let a = a.saturating_sub(cell.start);
                        let z = z.saturating_sub(cell.start).min(cell.len);
                        (a < z).then_some((a, z))
                    });
                    draw_text(
                        target,
                        &cell.layout,
                        r.left + cell.origin_x(),
                        top + Y_PAD,
                        palette.selection,
                        local,
                    );
                    target.rt.PopAxisAlignedClip();
                }
                target
                    .fill
                    .SetColor(&if i == 0 { ink } else { color(palette.divider) });
                target.rt.FillRectangle(
                    &D2D_RECT_F {
                        top: bottom - if i == 0 { 1.5 } else { 1.0 },
                        ..strip
                    },
                    &target.fill,
                );
            }
            target.row_ink.SetColor(&color(palette.edge));
            target.rt.DrawRectangle(&r, &target.row_ink, 1.0, None);
        }
    }
}
