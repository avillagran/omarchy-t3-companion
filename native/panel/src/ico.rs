use fltk_omarchy::media::{self, Fit, Limits, Target};

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

pub fn decode(bytes: &[u8], size: u32) -> Option<(i32, i32, Vec<u8>)> {
    if bytes.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = usize::from(u16_at(bytes, 4)?).min(64);
    let mut entries = (0..count)
        .filter_map(|n| {
            let at = 6 + n * 16;
            let width = match *bytes.get(at)? {
                0 => 256,
                n => u32::from(n),
            };
            let height = match *bytes.get(at + 1)? {
                0 => 256,
                n => u32::from(n),
            };
            let offset = u32_at(bytes, at + 12)? as usize;
            let length = u32_at(bytes, at + 8)? as usize;
            let data = bytes.get(offset..offset.checked_add(length)?)?;
            Some((width.abs_diff(size), width, height, data))
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|e| e.0);
    for (_, width, height, data) in entries {
        if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            let limits = Limits {
                max_input_bytes: 262144,
                max_pixels: 65536,
                max_frames: 1,
                max_output_bytes: 262144,
            };
            if let Ok(decoded) = media::decode(
                data,
                Target::new(size, size, Fit::Contain),
                &limits,
                &|| false,
            ) {
                let bitmap = decoded.first();
                return Some((
                    bitmap.width as i32,
                    bitmap.height as i32,
                    bitmap.rgba().to_vec(),
                ));
            }
            continue;
        }
        let header = u32_at(data, 0)? as usize;
        let depth = u16_at(data, 14)?;
        if header < 40
            || !matches!(depth, 24 | 32)
            || u32_at(data, 16)? != 0
            || u32_at(data, 4)? != width
            || u32_at(data, 8)? != height * 2
        {
            continue;
        }
        let stride = (width as usize * usize::from(depth) + 31) / 32 * 4;
        let pixels = data.get(header..header.checked_add(stride * height as usize)?)?;
        let mask_stride = (width as usize + 31) / 32 * 4;
        let mask = data.get(header + pixels.len()..);
        let has_alpha = depth == 32 && pixels.chunks(4).any(|p| p[3] != 0);
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height as usize {
            let bottom = height as usize - y - 1;
            for x in 0..width as usize {
                let at = bottom * stride + x * usize::from(depth / 8);
                let alpha = if has_alpha {
                    pixels[at + 3]
                } else if mask
                    .and_then(|m| m.get(bottom * mask_stride + x / 8))
                    .is_some_and(|v| v & (0x80 >> (x % 8)) != 0)
                {
                    0
                } else {
                    255
                };
                rgba.extend_from_slice(&[pixels[at + 2], pixels[at + 1], pixels[at], alpha]);
            }
        }
        return Some((width as i32, height as i32, rgba));
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn decodes_bottom_up_dib_and_rejects_out_of_bounds_payloads() {
        let mut icon = vec![0; 22 + 40 + 4 + 4];
        icon[..6].copy_from_slice(&[0, 0, 1, 0, 1, 0]);
        icon[6] = 1;
        icon[7] = 1;
        icon[14..18].copy_from_slice(&48u32.to_le_bytes());
        icon[18..22].copy_from_slice(&22u32.to_le_bytes());
        icon[22..26].copy_from_slice(&40u32.to_le_bytes());
        icon[26..30].copy_from_slice(&1u32.to_le_bytes());
        icon[30..34].copy_from_slice(&2u32.to_le_bytes());
        icon[36..38].copy_from_slice(&32u16.to_le_bytes());
        icon[62..66].copy_from_slice(&[3, 2, 1, 255]);
        assert_eq!(super::decode(&icon, 16), Some((1, 1, vec![1, 2, 3, 255])));
        icon[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(super::decode(&icon, 16).is_none());
        assert!(super::decode(b"bad", 16).is_none());
    }
}
