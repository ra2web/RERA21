//! The browser normally presents the art and the text layer at 1:1.
//! Keep the reusable label cache immutable and write the display plane once.
use crate::canvas::{Canvas, as_pixels, as_pixels_mut};

pub(crate) fn composite_web(base: &Canvas, ink: &Canvas, out: &mut Canvas) {
    debug_assert_eq!((ink.w, ink.h), (out.w, out.h));
    if (base.w, base.h) != (out.w, out.h) {
        out.pixels.copy_from_slice(&ink.pixels);
        super::composite(base, out);
        return;
    }
    let art = as_pixels(&base.pixels);
    let labels = as_pixels(&ink.pixels);
    rera21_parallel::for_each_frame_slice(as_pixels_mut(&mut out.pixels), |start, part| {
        for ((out, &bg), &fg) in part.iter_mut().zip(&art[start..]).zip(&labels[start..]) {
            // Most pixels have no ink. Force opaque output even for art with alpha.
            if fg == [0; 4] {
                *out = (u32::from_le_bytes(bg) | 0xff00_0000).to_le_bytes();
            } else if fg[3] == 255 {
                *out = fg;
            } else {
                let inv = 255 - u32::from(fg[3]);
                for k in 0..3 {
                    out[k] = fg[k].saturating_add(((u32::from(bg[k]) * inv + 127) / 255) as u8);
                }
                out[3] = 255;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(w: usize, h: usize) -> Canvas {
        Canvas {
            w,
            h,
            pixels: vec![0; w * h * 4],
            labels: Default::default(),
        }
    }

    #[test]
    fn unscaled_matches_snapshot_for_all_ink_coverages_and_backgrounds() {
        // Include a partial final partition and transparent art. Every coverage
        // meets every background value in the first 65,536 pixels.
        let mut art = plane(1025, 257);
        let mut labels = plane(art.w, art.h);
        for (i, (base, ink)) in as_pixels_mut(&mut art.pixels)
            .iter_mut()
            .zip(as_pixels_mut(&mut labels.pixels))
            .enumerate()
        {
            let a = i as u8;
            let channel = (i >> 8) as u8;
            *base = [channel, 255 - channel, channel, a];
            *ink = [a / 2, a, 0, a];
        }
        let mut expected = labels.clone();
        crate::present::composite(&art, &mut expected);
        let mut out = plane(art.w, art.h);
        out.pixels.fill(173);
        composite_web(&art, &labels, &mut out);
        assert_eq!(out.pixels, expected.pixels);
    }

    #[test]
    fn scaled_art_preserves_display_space_text_and_linear_filtering() {
        let mut art = plane(2, 1);
        art.pixels[4..].fill(255);
        let mut ink = plane(3, 1);
        ink.pixels[4..8].copy_from_slice(&[128, 0, 0, 128]);
        let mut out = plane(3, 1);
        composite_web(&art, &ink, &mut out);
        assert_eq!(
            out.pixels,
            [0, 0, 0, 255, 222, 94, 94, 255, 255, 255, 255, 255]
        );
    }
}
