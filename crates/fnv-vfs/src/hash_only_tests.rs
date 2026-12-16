//! Archived files found by their hashes when the archive's names cannot give their path
//! (#6139): an archive written without its name tables, one whose names disagree with the
//! hashes stored beside them, and how such files rank against the other sources. Every
//! archive is made here; the paths are the ones the player's report named.
use super::Vfs;
use fnv_bsa::{encode_block, flags, write_archive, Archive, WriteFile, WriteFolder};
use std::path::PathBuf;

const CABINET: &str = "meshes\\architecture\\goodsprings\\nv_vitomaticvigortester_cabinet02.nif";
const BARRICADE: &str = "meshes\\architecture\\doornoenter\\doorbarricade.nif";
const TONGUE: &str = "textures\\characters\\mouth\\tonguehuman_n.dds";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let dir = std::env::temp_dir().join(format!("nvf-vfs-hash-only-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Folder(dir)
    }

    /// Write archive `name` holding `files` (path, contents) with `archive_flags`; the data
    /// blocks carry their paths when the flags embed them. Gives the bytes written.
    fn archive(&self, name: &str, archive_flags: u32, files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut folders: Vec<WriteFolder> = Vec::new();
        for (path, data) in files {
            let (dir, file) = path.rsplit_once('\\').unwrap();
            let embed = (archive_flags & flags::EMBED_FILE_NAMES != 0).then_some(path.as_bytes());
            let record = WriteFile { name: file.as_bytes().to_vec(), size_flag_bits: 0, data: encode_block(data, false, embed) };
            match folders.iter_mut().find(|f| f.name == dir.as_bytes()) {
                Some(f) => f.files.push(record),
                None => folders.push(WriteFolder { name: dir.as_bytes().to_vec(), files: vec![record] }),
            }
        }
        let mut bytes = Vec::new();
        write_archive(&mut bytes, archive_flags, 0x1, 0, &folders).unwrap();
        std::fs::write(self.0.join(name), &bytes).unwrap();
        bytes
    }

    fn open(&self, archives: &[&str]) -> Vfs {
        Vfs::open(&self.0, &archives.iter().map(|a| a.to_string()).collect::<Vec<_>>()).unwrap()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn read(vfs: &Vfs, path: &str) -> Option<Vec<u8>> {
    vfs.read(path).map(|r| r.unwrap())
}

/// An archive with no folder or file names (flags 0x1 and 0x2 clear), with and without
/// its paths embedded in the data: every file is still found, by every way of reading,
/// in any case and with either slash, though no path of it can be listed.
#[test]
fn an_archive_without_names_is_read_by_hash() {
    for embed in [0, flags::EMBED_FILE_NAMES] {
        let dir = Folder::new(&format!("nameless-{embed}"));
        dir.archive("Fallout - Meshes.bsa", embed | 0x80, &[(CABINET, b"cabinet"), (BARRICADE, b"barricade"), (TONGUE, b"tongue")]);
        let archive = Archive::open(dir.0.join("Fallout - Meshes.bsa")).unwrap();
        assert!(!archive.names_present());
        assert_eq!(archive.hash_only.len(), 3, "every file is found by hash only");
        assert!(archive.find(BARRICADE).is_some(), "the archive's own lookup finds it too");
        let vfs = dir.open(&["Fallout - Meshes.bsa"]);
        assert_eq!(read(&vfs, CABINET).as_deref(), Some(&b"cabinet"[..]), "embed {embed}");
        assert_eq!(read(&vfs, "Meshes/Architecture/DoorNoEnter/DoorBarricade.NIF").as_deref(), Some(&b"barricade"[..]));
        assert!(vfs.exists(TONGUE));
        assert_eq!(vfs.source_of(TONGUE), Some("Fallout - Meshes.bsa"));
        assert_eq!(vfs.read_prefix(TONGUE, 3).unwrap(), b"ton");
        assert_eq!(vfs.read_at_most(TONGUE, 1 << 20, 1 << 20).unwrap().unwrap(), b"tongue");
        assert_eq!(vfs.read_archived(TONGUE).unwrap().unwrap(), b"tongue");
        assert_eq!(vfs.independent_reader().read(BARRICADE).unwrap().unwrap(), b"barricade");
        assert!(read(&vfs, "meshes\\architecture\\doornoenter\\doorbarricade02.nif").is_none(), "a file it does not have");
        assert!(vfs.paths(|_| true).is_empty(), "no path is made up for a file without a name");
    }
}

/// Names that do not hash to the hashes stored beside them (here a file name changed by
/// one letter after writing): the path the hashes say is found, and the stored name still
/// reads as before.
#[test]
fn names_that_disagree_with_their_hashes_are_read_by_hash() {
    let dir = Folder::new("mismatch");
    let mut bytes = dir.archive("Fallout - Meshes.bsa", flags::DIR_NAMES | flags::FILE_NAMES, &[(BARRICADE, b"barricade"), (CABINET, b"cabinet")]);
    let at = bytes.windows(18).position(|w| w == b"doorbarricade.nif\0").unwrap();
    bytes[at + 12] = b'f';
    std::fs::write(dir.0.join("Fallout - Meshes.bsa"), &bytes).unwrap();
    let archive = Archive::open(dir.0.join("Fallout - Meshes.bsa")).unwrap();
    assert!(archive.names_present());
    assert_eq!(archive.hash_only.len(), 1, "only the renamed file: {:?}", archive.hash_only);
    assert!(archive.warnings.iter().any(|w| w.code == "file_hash_mismatch"));
    assert!(archive.find(BARRICADE).is_some());
    let vfs = dir.open(&["Fallout - Meshes.bsa"]);
    assert_eq!(read(&vfs, BARRICADE).as_deref(), Some(&b"barricade"[..]));
    assert_eq!(read(&vfs, "meshes\\architecture\\doornoenter\\doorbarricadf.nif").as_deref(), Some(&b"barricade"[..]), "the stored name as before");
    assert_eq!(read(&vfs, CABINET).as_deref(), Some(&b"cabinet"[..]));
}

/// A file found by hash ranks by its archive as one found by name does: a higher archive
/// wins either way, a loose file is above both, and the archive copy under a loose file is
/// still the highest archive's.
#[test]
fn files_found_by_hash_keep_the_archive_order() {
    let dir = Folder::new("order");
    let named = flags::DIR_NAMES | flags::FILE_NAMES;
    dir.archive("Low Named.bsa", named, &[(BARRICADE, b"low named"), (CABINET, b"low named")]);
    dir.archive("Nameless.bsa", 0, &[(BARRICADE, b"nameless"), (CABINET, b"nameless"), (TONGUE, b"nameless")]);
    dir.archive("High Named.bsa", named, &[(CABINET, b"high named")]);
    let loose = dir.0.join("textures\\characters\\mouth".replace('\\', std::path::MAIN_SEPARATOR_STR));
    std::fs::create_dir_all(&loose).unwrap();
    std::fs::write(loose.join("TongueHuman_n.dds"), b"loose").unwrap();
    let vfs = dir.open(&["Low Named.bsa", "Nameless.bsa", "High Named.bsa"]);
    assert_eq!(read(&vfs, BARRICADE).as_deref(), Some(&b"nameless"[..]), "the higher archive, found by hash");
    assert_eq!(vfs.source_of(BARRICADE), Some("Nameless.bsa"));
    assert_eq!(read(&vfs, CABINET).as_deref(), Some(&b"high named"[..]), "a higher archive found by name");
    assert_eq!(read(&vfs, TONGUE).as_deref(), Some(&b"loose"[..]), "a loose file above every archive");
    assert_eq!(vfs.read_archived(TONGUE).unwrap().unwrap(), b"nameless", "the archive copy the loose file hides");
    assert_eq!(vfs.independent_reader().read(BARRICADE).unwrap().unwrap(), b"nameless");
}

/// The archive that holds a path's folder but not the file is named, the highest of
/// them; a file that is found, or whose folder no archive has, names none.
#[test]
fn an_archive_with_the_folder_but_not_the_file_is_named() {
    let dir = Folder::new("lacking");
    let named = flags::DIR_NAMES | flags::FILE_NAMES;
    dir.archive("Fallout - Meshes.bsa", named, &[("meshes\\architecture\\goodsprings\\other.nif", b"x"), (BARRICADE, b"barricade")]);
    dir.archive("Mod.bsa", named, &[("meshes\\mod\\gun.nif", b"x")]);
    let vfs = dir.open(&["Fallout - Meshes.bsa", "Mod.bsa"]);
    assert_eq!(vfs.archive_lacking(CABINET), Some("Fallout - Meshes.bsa"));
    assert_eq!(vfs.archive_lacking("Meshes/Architecture/Goodsprings/NV_VitomaticVigorTester_Cabinet02.nif"), Some("Fallout - Meshes.bsa"));
    assert_eq!(vfs.archive_lacking(BARRICADE), None, "found");
    assert_eq!(vfs.archive_lacking("meshes\\nowhere\\thing.nif"), None, "no archive has the folder");
}
