//! 截图的解码、缩放与编码。

use std::io::{self, Cursor};

use png::{BitDepth, ColorType, Compression, Decoder, Encoder, Info, Transformations};

const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// 每个像素依次为红、绿、蓝、不透明度的图片。
#[derive(Clone, PartialEq, Debug)]
pub struct Picture {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    /// 设备屏幕的颜色配置，保存时原样写回。
    profile: Option<Vec<u8>>,
}

/// 命令输出中的 PNG。`screencap` 可能先输出警告，没有图片时返回 `None`。
pub fn find_png(output: &[u8]) -> Option<&[u8]> {
    let start = output.windows(SIGNATURE.len()).position(|bytes| bytes == SIGNATURE)?;
    Some(&output[start..])
}

impl Picture {
    pub fn decode(png: &[u8]) -> io::Result<Self> {
        let mut decoder = Decoder::new(Cursor::new(png));
        decoder.set_transformations(Transformations::normalize_to_color8() | Transformations::ALPHA);
        let mut reader = decoder.read_info()?;
        let size = reader.output_buffer_size().ok_or_else(|| io::Error::other("The image is too large"))?;
        let mut data = vec![0; size];
        let frame = reader.next_frame(&mut data)?;
        data.truncate(frame.buffer_size());
        let pixels = match frame.color_type {
            ColorType::GrayscaleAlpha => data.as_chunks::<2>().0.iter().flat_map(|&[c, alpha]| [c, c, c, alpha]).collect(),
            // 其他格式都已由上面的选项转为 RGBA。
            _ => data,
        };
        let profile = reader.info().icc_profile.as_ref().map(|profile| profile.to_vec());
        Ok(Self { width: frame.width, height: frame.height, pixels, profile })
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        let mut info = Info::with_size(self.width, self.height);
        info.color_type = ColorType::Rgba;
        info.bit_depth = BitDepth::Eight;
        info.icc_profile = self.profile.as_deref().map(Into::into);
        let mut out = Vec::new();
        let mut encoder = Encoder::with_info(&mut out, info)?;
        encoder.set_compression(Compression::Fast);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&self.pixels)?;
        writer.finish()?;
        Ok(out)
    }

    /// 缩小到原图的百分之 `percent`。
    pub fn scaled(&self, percent: usize) -> Self {
        let side = |side: u32| ((side as usize * percent + 50) / 100).max(1) as u32;
        self.resized(side(self.width), side(self.height))
    }

    /// 缩小到给定大小，每个像素取所覆盖区域的平均值。
    fn resized(&self, width: u32, height: u32) -> Self {
        let (w, h) = (self.width as usize, self.height as usize);
        // 颜色先乘以不透明度，透明的像素不影响结果。
        let source: Vec<f32> = self
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|c| {
                let alpha = f32::from(c[3]) / 255.0;
                [f32::from(c[0]) * alpha, f32::from(c[1]) * alpha, f32::from(c[2]) * alpha, f32::from(c[3])]
            })
            .collect();
        let columns = spans(w, width as usize);
        let mut narrow = Vec::with_capacity(width as usize * h * 4);
        for row in source.chunks_exact(w * 4) {
            for span in &columns {
                narrow.extend_from_slice(&average(span, |x| &row[x * 4..x * 4 + 4]));
            }
        }
        let stride = width as usize * 4;
        let mut pixels = Vec::with_capacity(stride * height as usize);
        for span in spans(h, height as usize) {
            for x in (0..stride).step_by(4) {
                let [red, green, blue, alpha] = average(&span, |y| &narrow[y * stride + x..y * stride + x + 4]);
                let opacity = (alpha / 255.0).max(f32::EPSILON);
                pixels.extend([red / opacity, green / opacity, blue / opacity, alpha].map(|value| value.round() as u8));
            }
        }
        Self { width, height, pixels, profile: self.profile.clone() }
    }
}

/// 把 `from` 个像素变成 `to` 个时，每个新像素覆盖的原像素及其比重。
fn spans(from: usize, to: usize) -> Vec<Vec<(usize, f32)>> {
    let step = from as f64 / to as f64;
    let span = |i: usize| {
        let (start, end) = (i as f64 * step, (i + 1) as f64 * step);
        let last = (end.ceil() as usize).min(from);
        let covered = |at: usize| ((end.min((at + 1) as f64) - start.max(at as f64)) / step) as f32;
        (start as usize..last).map(|at| (at, covered(at))).collect()
    };
    (0..to).map(span).collect()
}

fn average<'a>(span: &[(usize, f32)], pixel: impl Fn(usize) -> &'a [f32]) -> [f32; 4] {
    let mut sum = [0.0; 4];
    for &(at, weight) in span {
        for (total, value) in sum.iter_mut().zip(pixel(at)) {
            *total += value * weight;
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每个像素的红色分量是它的编号。
    fn numbered(width: u32, height: u32) -> Picture {
        let pixels = (0..width * height).flat_map(|i| [i as u8, 0, 0, 255]).collect();
        Picture { width, height, pixels, profile: Some(b"profile".to_vec()) }
    }

    fn reds(picture: &Picture) -> Vec<u8> {
        picture.pixels.chunks(4).map(|pixel| pixel[0]).collect()
    }

    #[test]
    fn survives_png() {
        let picture = numbered(3, 2);
        let png = picture.encode().unwrap();
        assert_eq!(Picture::decode(&png).unwrap(), picture);
        let output = [b"[Warning] Multiple displays were found\n", png.as_slice()].concat();
        assert_eq!(find_png(&output), Some(png.as_slice()));
        assert_eq!(find_png(b"Capturing failed."), None);
        assert!(Picture::decode(&png[..png.len() / 2]).is_err());
    }

    #[test]
    fn converts_to_rgba() {
        let decoded = |color_type, data: &[u8]| {
            let mut png = Vec::new();
            let mut encoder = Encoder::new(&mut png, 2, 1);
            encoder.set_color(color_type);
            if color_type == ColorType::Indexed {
                encoder.set_palette(vec![1, 2, 3, 4, 5, 6]);
            }
            encoder.write_header().unwrap().write_image_data(data).unwrap();
            Picture::decode(&png).unwrap().pixels
        };
        assert_eq!(decoded(ColorType::Rgb, &[1, 2, 3, 4, 5, 6]), [1, 2, 3, 255, 4, 5, 6, 255]);
        assert_eq!(decoded(ColorType::Indexed, &[0, 1]), [1, 2, 3, 255, 4, 5, 6, 255]);
        assert_eq!(decoded(ColorType::Grayscale, &[7, 8]), [7, 7, 7, 255, 8, 8, 8, 255]);
        assert_eq!(decoded(ColorType::GrayscaleAlpha, &[7, 9, 8, 0]), [7, 7, 7, 9, 8, 8, 8, 0]);
    }

    #[test]
    fn averages_when_scaled() {
        assert_eq!(reds(&numbered(4, 2).scaled(50)), [3, 5]);
        assert_eq!(reds(&numbered(3, 1).resized(2, 1)), [0, 2]);
        let mut half = numbered(2, 1);
        half.pixels = vec![200, 0, 0, 255, 0, 0, 0, 0];
        assert_eq!(half.scaled(50).pixels, [200, 0, 0, 128]);
    }
}
