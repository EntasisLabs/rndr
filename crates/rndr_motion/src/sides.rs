//! Models whose pictures and numbers are in files of their own, as those in many packs
//! are.

use std::path::{Path, PathBuf};

use base64::prelude::{Engine, BASE64_STANDARD};
use serde_json::Value;

/// Where else pictures are, next to the file or next to the folder it is in.
const FOLDERS: [&str; 4] = ["", "Textures", "textures", "../Textures"];

/// A glTF file, and the numbers after its text when it is a `.glb` file.
pub(crate) struct File<'a> {
    pub json: Value,
    pub rest: Option<&'a [u8]>,
}

fn split(file: &[u8]) -> Option<File<'_>> {
    if !file.starts_with(b"glTF") {
        let json = serde_json::from_slice(file).ok()?;
        return Some(File { json, rest: None });
    }
    let size = file.get(12..16)?.try_into().ok()?;
    let end = 20_usize.checked_add(u32::from_le_bytes(size) as usize)?;
    let json = serde_json::from_slice(file.get(20..end)?).ok()?;
    let rest = file.get(end..);
    Some(File { json, rest })
}

impl<'a> File<'a> {
    /// `None` when it isn't one, or is damaged.
    pub fn split(file: &'a [u8]) -> Option<Self> {
        split(file)
    }

    pub fn join(&self) -> Vec<u8> {
        let mut text = self.json.to_string().into_bytes();
        let Some(rest) = self.rest else {
            return text;
        };
        text.resize(text.len().next_multiple_of(4), b' ');
        let size = |bytes: usize| u32::try_from(bytes).unwrap_or(u32::MAX).to_le_bytes();
        let mut file = b"glTF\x02\0\0\0".to_vec();
        file.extend(size(20 + text.len() + rest.len()));
        file.extend(size(text.len()));
        file.extend(b"JSON");
        file.extend(text);
        file.extend(rest);
        file
    }
}

/// What an address in a file says once `%20` is a space.
fn plain(address: &str) -> String {
    let bytes = address.as_bytes();
    let mut all = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| address.get(at + 1..at + 3));
        let code = code
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        all.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&all).replace('\\', "/")
}

/// Where a file named in another one in `folder` is. Only what a model needs is ever
/// looked at, and no further away than in a folder next to this one, so that none can
/// take along something private.
fn find(folder: &Path, address: &str, kinds: &[&str]) -> Option<PathBuf> {
    let address = plain(address);
    let path = Path::new(&address);
    let kind = path.extension()?.to_str()?.to_lowercase();
    if !kinds.contains(&kind.as_str()) {
        return None;
    }
    let far = address
        .strip_prefix("../")
        .unwrap_or(&address)
        .contains("..");
    let beside = (path.is_relative() && !far).then(|| folder.join(path));
    let name = path.file_name()?;
    let others = FOLDERS.iter().map(|other| folder.join(other).join(name));
    beside.into_iter().chain(others).find(|path| path.is_file())
}

/// The file at `path`, with all it needs in it.
pub(crate) fn open(path: &Path, meshes: bool) -> Result<Vec<u8>, String> {
    let file = std::fs::read(path).map_err(|e| e.to_string())?;
    let file = crate::model::guarded(|| Ok(crate::fbx::to_glb(&file, meshes)?.into_owned()))?;
    take_in(file, path.parent().unwrap_or(Path::new("")))
}

/// `file`, with what it only names the files of in it. Those are in `folder`. A picture
/// that isn't there stays out.
fn take_in(file: Vec<u8>, folder: &Path) -> Result<Vec<u8>, String> {
    let Some(mut parts) = split(&file) else {
        return Ok(file);
    };
    let mut changed = false;
    let kinds: [(&str, &[&str]); 2] = [("buffers", &["bin"]), ("images", &["png", "jpg", "jpeg"])];
    for (list, kinds) in kinds {
        let all = parts.json.get_mut(list).and_then(Value::as_array_mut);
        for one in all.into_iter().flatten() {
            let address = one.get("uri").and_then(Value::as_str);
            let Some(address) = address.filter(|uri| !uri.starts_with("data:")) else {
                continue;
            };
            let Some(path) = find(folder, address, kinds) else {
                if list == "images" {
                    continue;
                }
                return Err(format!("a part of it is missing: {}", plain(address)));
            };
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let kind = if list == "buffers" {
                "application/octet-stream"
            } else if bytes.starts_with(b"\x89PNG") {
                "image/png"
            } else {
                "image/jpeg"
            };
            let data = BASE64_STANDARD.encode(bytes);
            one["uri"] = Value::String(format!("data:{kind};base64,{data}"));
            changed = true;
        }
    }
    let whole = changed.then(|| parts.join());
    Ok(whole.unwrap_or(file))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{person, Model, Motions};

    /// A folder of its own, which is gone afterwards.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("rndr-sides-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            std::fs::create_dir_all(folder.join("models")).unwrap();
            Self(folder)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
            let path = self.0.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, bytes).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A person whose numbers are in one file and whose picture is in another.
    fn apart() -> (Value, Vec<u8>) {
        let file = person::glb();
        let parts = split(&file).unwrap();
        let mut json = parts.json;
        // Past the size and the kind of the chunk.
        let bin = parts.rest.unwrap()[8..].to_vec();
        json["buffers"][0]["uri"] = json!("my%20person.bin");
        json["images"] = json!([{"uri": "Textures/colormap.png"}]);
        json["textures"] = json!([{"source": 0}]);
        json["materials"] = json!([{"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}}]);
        for mesh in json["meshes"].as_array_mut().unwrap() {
            for piece in mesh["primitives"].as_array_mut().unwrap() {
                piece["material"] = json!(0);
            }
        }
        (json, bin)
    }

    #[test]
    fn a_model_in_several_files_is_read_like_one() {
        let folder = Folder::new("several");
        let (json, bin) = apart();
        let path = folder.write("models/person.gltf", json.to_string().as_bytes());
        let error = Model::open(&path).unwrap_err();
        assert!(error.contains("my person.bin"), "{error}");
        folder.write("models/my person.bin", &bin);
        let model = Model::open(&path).unwrap();
        assert!(!model.has_pictures());
        // Next to the folder is where some packs have them.
        folder.write("Textures/colormap.png", b"\x89PNG and so on");
        let model = Model::open(&path).unwrap();
        assert!(model.has_pictures());
        assert_eq!(model.size(), Model::read(person::glb()).unwrap().size());
        assert!(Motions::open(&path).is_ok());
        // Once it is read it is whole.
        assert!(Model::read(model.file().to_vec()).unwrap().has_pictures());
    }

    #[test]
    fn a_glb_file_with_a_picture_beside_it_stays_one() {
        let folder = Folder::new("glb");
        let (mut json, bin) = apart();
        json["buffers"][0].as_object_mut().unwrap().remove("uri");
        let mut rest = u32::try_from(bin.len()).unwrap().to_le_bytes().to_vec();
        rest.extend(b"BIN\0");
        rest.extend(&bin);
        let rest = Some(&rest[..]);
        let path = folder.write("person.glb", &File { json, rest }.join());
        assert!(!Model::open(&path).unwrap().has_pictures());
        folder.write("Textures/colormap.png", b"\x89PNG and so on");
        let model = Model::open(&path).unwrap();
        assert!(model.has_pictures() && model.file().starts_with(b"glTF"));
    }

    #[test]
    fn nothing_but_pictures_and_numbers_is_taken_along() {
        let folder = Folder::new("private");
        let inner = folder.0.join("models/people");
        std::fs::create_dir_all(&inner).unwrap();
        folder.write("secret.txt", b"mine");
        folder.write("secret.png", b"mine");
        let find = |address| find(&inner, address, &["png"]);
        assert_eq!(find("../secret.txt"), None);
        assert_eq!(find("../../secret.png"), None);
        let near = folder.write("models/skins/one.png", b"");
        assert_eq!(
            find("../skins/one.png").map(|p| p.canonicalize().unwrap()),
            near.canonicalize().ok()
        );
        let whole = folder.0.join("secret.png");
        assert_eq!(find(whole.to_str().unwrap()), None);
        let own = folder.write("models/people/Skin 1.png", b"");
        assert_eq!(find("C:\\Art\\Skin 1.png"), Some(own));
    }
}
