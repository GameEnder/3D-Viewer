use std::io::{self, Read};

pub const LIMIT: u64 = 64 * 1024 * 1024;

pub fn read_bounded(reader: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut limited = reader.take(LIMIT);
    limited.read_to_end(&mut bytes)?;
    if limited.limit() == 0 && limited.into_inner().read(&mut [0])? != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

pub fn extension(name: Option<&str>, bytes: &[u8]) -> Option<&'static str> {
    const EXTENSIONS: [&str; 9] = [
        "glb", "gltf", "ply", "obj", "stl", "3mf", "fbx", "nif", "ma",
    ];
    if let Some((_, suffix)) = name.and_then(|s| s.rsplit_once('.'))
        && let Some(ext) = EXTENSIONS
            .into_iter()
            .find(|e| e.eq_ignore_ascii_case(suffix))
    {
        return Some(ext);
    }
    for (prefix, ext) in [
        (&b"glTF"[..], "glb"),
        (b"PK\x03\x04", "3mf"),
        (b"Kaydara FBX Binary", "fbx"),
        (b"Gamebryo File Format", "nif"),
        (b"NetImmerse File Format", "nif"),
    ] {
        if bytes.starts_with(prefix) {
            return Some(ext);
        }
    }
    if let Some(n) = bytes.get(80..84)
        && bytes.len() == 84 + 50 * u32::from_le_bytes(n.try_into().ok()?) as usize
    {
        return Some("stl");
    }
    let head = &bytes[..bytes.len().min(64 * 1024)];
    for line in head.split(|&c| c == b'\n') {
        let line = line.trim_ascii_start();
        if line.starts_with(b"{") {
            return Some("gltf");
        }
        if line.starts_with(b"//Maya") {
            return Some("ma");
        }
        match line.split(u8::is_ascii_whitespace).next()? {
            b"ply" => return Some("ply"),
            b"solid" | b"facet" => return Some("stl"),
            b"v" | b"mtllib" | b"vn" | b"vt" | b"o" | b"g" | b"f" => return Some("obj"),
            b"requires" | b"createNode" | b"currentUnit" => return Some("ma"),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn bounded_even_without_stream_metadata() {
        let oversized = std::io::repeat(0).take(64 * 1024 * 1024 + 1);
        assert!(read_bounded(oversized).is_err());
        assert_eq!(read_bounded(&b"glTF"[..]).unwrap(), b"glTF");
    }

    #[test]
    fn identifies_unnamed_models_and_named_streams() {
        assert_eq!(extension(Some("model.OBJ"), b""), Some("obj"));
        for (ext, bytes) in [
            ("glb", &b"glTF"[..]),
            ("gltf", b" \n{"),
            ("ply", b"ply\n"),
            ("obj", b"# mesh\nv 1 2 3"),
            ("3mf", b"PK\x03\x04"),
            ("fbx", b"Kaydara FBX Binary  \0"),
            ("ma", b"//Maya ASCII"),
            ("nif", b"Gamebryo File Format"),
            ("stl", b"solid example"),
            ("stl", &[0; 84]),
        ] {
            assert_eq!(extension(None, bytes), Some(ext));
        }
        assert_eq!(extension(None, b"garbage"), None);
    }
}
