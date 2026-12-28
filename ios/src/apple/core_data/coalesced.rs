//! Unreal Engine 3 `Coalesced_*.bin` settings parser and texture LOD-bias rewriter.
//!
//! Used by `crate::apple::services::paths` when intercepting `CookedIPhone/Coalesced_*.bin` reads.
//! Uses only the Rust standard library; encrypted files fail layout validation and stay untouched.
//!
//! Device sections (`[SystemSettings<device>]`) drop top mip levels when a texture group has a
//! positive `LODBias`. [`full_size_textures`] lowers biases in `1..99` back to `0` while keeping
//! `99` and above (the engine's sentinel for textures that must never load).
//!
//! Main parts, in order: format constants, `Text`/`File`/`Reader` parser types,
//! `full_size_textures`, private binary read/write and bias helpers, and unit tests.

const FIELD_BYTES: usize = 4;
const WIDE_UNIT_BYTES: usize = 2;
const MIN_LOWERABLE_BIAS: u32 = 1;
const NEVER_LOAD_BIAS: u32 = 99;

/// Text as the coalesced file stores it: 8-bit ASCII, or UTF-16 (indicated by a negative length).
#[derive(Clone, Debug, PartialEq)]
struct Text {
    value: String,
    wide: bool,
}

#[derive(Debug, PartialEq)]
struct File {
    name: Text,
    sections: Vec<(Text, Vec<(Text, Text)>)>,
}

struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl Reader<'_> {
    fn count(&mut self) -> Option<usize> {
        let value = i32::from_le_bytes(
            self.bytes
                .get(self.offset..self.offset + FIELD_BYTES)?
                .try_into()
                .ok()?,
        );
        self.offset += FIELD_BYTES;
        // Each entry takes at least four bytes, so more than what remains is not this layout.
        usize::try_from(value)
            .ok()
            .filter(|&entry_count| entry_count <= (self.bytes.len() - self.offset) / FIELD_BYTES)
    }

    fn text(&mut self) -> Option<Text> {
        let length = i32::from_le_bytes(
            self.bytes
                .get(self.offset..self.offset + FIELD_BYTES)?
                .try_into()
                .ok()?,
        );
        self.offset += FIELD_BYTES;
        if length == 0 {
            return Some(Text {
                value: String::new(),
                wide: false,
            });
        }
        let wide = length < 0;
        let units = length.unsigned_abs() as usize;
        let size = if wide {
            units.checked_mul(WIDE_UNIT_BYTES)?
        } else {
            units
        };
        let raw = self.bytes.get(self.offset..self.offset.checked_add(size)?)?;
        self.offset += size;
        let value = if wide {
            let units: Vec<u16> = raw
                .chunks_exact(WIDE_UNIT_BYTES)
                .map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]]))
                .collect();
            let (last, text) = units.split_last()?;
            if *last != 0 {
                return None;
            }
            String::from_utf16(text).ok()?
        } else {
            let (last, text) = raw.split_last()?;
            if *last != 0 || !text.is_ascii() {
                return None;
            }
            String::from_utf8(text.to_vec()).ok()?
        };
        Some(Text { value, wide })
    }
}

/// Returns settings with every device's texture groups at full size and the number of edits.
///
/// Returns `None` when `bytes` does not match the coalesced binary layout or nothing changed.
pub fn full_size_textures(bytes: &[u8]) -> Option<(Vec<u8>, usize)> {
    let mut files = read(bytes)?;
    let mut changed = 0;
    for file in &mut files {
        for (section, items) in &mut file.sections {
            if !section.value.starts_with("SystemSettings") {
                continue;
            }
            for (key, value) in items.iter_mut() {
                if !key.value.starts_with("TEXTUREGROUP_") {
                    continue;
                }
                if let Some(lowered) = without_bias(&value.value) {
                    value.value = lowered;
                    changed += 1;
                }
            }
        }
    }
    (changed > 0).then(|| (write(&files), changed))
}

fn read(bytes: &[u8]) -> Option<Vec<File>> {
    let mut reader = Reader { bytes, offset: 0 };
    let mut files = Vec::new();
    for _ in 0..reader.count()? {
        let name = reader.text()?;
        let mut sections = Vec::new();
        for _ in 0..reader.count()? {
            let section = reader.text()?;
            let mut items = Vec::new();
            for _ in 0..reader.count()? {
                items.push((reader.text()?, reader.text()?));
            }
            sections.push((section, items));
        }
        files.push(File { name, sections });
    }
    // The whole file must match this layout; trailing bytes indicate another format or encryption.
    (reader.offset == bytes.len()).then_some(files)
}

fn write(files: &[File]) -> Vec<u8> {
    fn write_count(output: &mut Vec<u8>, count: usize) {
        output.extend_from_slice(&(count as i32).to_le_bytes());
    }
    fn write_text(output: &mut Vec<u8>, text: &Text) {
        if text.value.is_empty() {
            write_count(output, 0);
        } else if text.wide {
            let units: Vec<u16> = text.value.encode_utf16().chain([0]).collect();
            output.extend_from_slice(&(-(units.len() as i32)).to_le_bytes());
            units
                .iter()
                .for_each(|unit| output.extend_from_slice(&unit.to_le_bytes()));
        } else {
            write_count(output, text.value.len() + 1);
            output.extend_from_slice(text.value.as_bytes());
            output.push(0);
        }
    }
    let mut output = Vec::new();
    write_count(&mut output, files.len());
    for file in files {
        write_text(&mut output, &file.name);
        write_count(&mut output, file.sections.len());
        for (section, items) in &file.sections {
            write_text(&mut output, section);
            write_count(&mut output, items.len());
            for (key, value) in items {
                write_text(&mut output, key);
                write_text(&mut output, value);
            }
        }
    }
    output
}

/// Rewrites `(...,LODBias=2,...)` to `LODBias=0`, or returns `None` when no bias needs lowering.
fn without_bias(value: &str) -> Option<String> {
    let start = value.find("LODBias=")? + "LODBias=".len();
    let digits = value[start..].bytes().take_while(u8::is_ascii_digit).count();
    let bias: u32 = value[start..start + digits].parse().ok()?;
    (MIN_LOWERABLE_BIAS..NEVER_LOAD_BIAS)
        .contains(&bias)
        .then(|| format!("{}0{}", &value[..start], &value[start + digits..]))
}

#[cfg(feature = "own_tests")]
mod tests {
    use super::*;

    fn ascii_text(value: &str) -> Text {
        Text {
            value: value.to_string(),
            wide: false,
        }
    }

    fn sample(bias: &str) -> Vec<u8> {
        write(&[File {
            name: Text {
                value: "..\\Config\\IPhone-Engine.ini".to_string(),
                wide: true,
            },
            sections: vec![
                (
                    ascii_text("SystemSettingsIPhone5S"),
                    vec![
                        (ascii_text("BasedOn"), ascii_text("SystemSettingsMobile")),
                        (
                            ascii_text("TEXTUREGROUP_World"),
                            ascii_text(&format!(
                                "(MinLODSize=1,MaxLODSize=4096,LODBias={bias},MinMagFilter=aniso)"
                            )),
                        ),
                        (
                            ascii_text("TEXTUREGROUP_Shadowmap"),
                            ascii_text("(MinLODSize=1,LODBias=99,NumStreamedMips=3)"),
                        ),
                        (ascii_text("MaxAnisotropy"), ascii_text("2")),
                    ],
                ),
                (
                    ascii_text("Engine.Engine"),
                    vec![(ascii_text("TEXTUREGROUP_World"), ascii_text("(LODBias=2)"))],
                ),
            ],
        }])
    }

    #[own_test]
    fn reads_back_what_it_writes() {
        let bytes = sample("1");
        assert_eq!(write(&read(&bytes).unwrap()), bytes);
    }

    #[own_test]
    fn texture_groups_go_back_to_full_size() {
        let (bytes, changed) = full_size_textures(&sample("2")).unwrap();
        assert_eq!(changed, 1);
        let files = read(&bytes).unwrap();
        let (_, items) = &files[0].sections[0];
        assert_eq!(
            items[1].1.value,
            "(MinLODSize=1,MaxLODSize=4096,LODBias=0,MinMagFilter=aniso)"
        );
        // "Never load" stays, and so does everything outside the device settings.
        assert_eq!(items[2].1.value, "(MinLODSize=1,LODBias=99,NumStreamedMips=3)");
        assert_eq!(files[0].sections[1].1[0].1.value, "(LODBias=2)");
        assert_eq!(files[0].name.value, "..\\Config\\IPhone-Engine.ini");
    }

    #[own_test]
    fn left_alone_when_nothing_to_change_or_not_this_layout() {
        assert!(full_size_textures(&sample("0")).is_none());
        // Encrypted settings (random-looking bytes) and cut-off files aren't read.
        let noise: Vec<u8> = (0..4096u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        assert!(full_size_textures(&noise).is_none());
        let whole = sample("1");
        assert!(full_size_textures(&whole[..whole.len() - 3]).is_none());
        assert!(full_size_textures(&[]).is_none());
    }
}
