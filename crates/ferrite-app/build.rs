//! Embeds the multi-size notepad icon (`assets/icon.ico`) into the Windows
//! executable as native `RT_GROUP_ICON` / `RT_ICON` resources so Explorer, the
//! taskbar, Alt+Tab and shortcuts all show the notepad icon without runtime work.
//!
//! Implemented in pure Rust: it writes a COFF object with a single `.rsrc`
//! section plus RVA relocations for each `IMAGE_RESOURCE_DATA_ENTRY`, which the
//! GNU and MSVC linkers both accept directly (no `rc.exe` or `windres` needed).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn align_up(value: usize, align: usize) -> usize {
    (value + align - 1) & !(align - 1)
}

struct IcoImage {
    width: u8,
    height: u8,
    colors: u8,
    planes: u16,
    bit_count: u16,
    bytes: Vec<u8>,
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let slice = data.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let slice = data.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn parse_ico(data: &[u8]) -> Vec<IcoImage> {
    let count = read_u16(data, 4).unwrap_or(0) as usize;
    let mut images = Vec::with_capacity(count);
    for index in 0..count {
        let entry = 6 + index * 16;
        let width = data.get(entry).copied().unwrap_or(0);
        let height = data.get(entry + 1).copied().unwrap_or(0);
        let colors = data.get(entry + 2).copied().unwrap_or(0);
        let planes = read_u16(data, entry + 4).unwrap_or(1);
        let bit_count = read_u16(data, entry + 6).unwrap_or(32);
        let size = read_u32(data, entry + 8).unwrap_or(0) as usize;
        let offset = read_u32(data, entry + 12).unwrap_or(0) as usize;
        if let Some(bytes) = data.get(offset..offset.saturating_add(size)) {
            images.push(IcoImage {
                width,
                height,
                colors,
                planes,
                bit_count,
                bytes: bytes.to_vec(),
            });
        }
    }
    images
}

struct DirectoryLayout {
    data: Vec<u8>,
    data_entries: Vec<(usize, usize)>, // (offset of OffsetToData field, resource byte length)
}

fn build_resource_section(images: &[IcoImage]) -> DirectoryLayout {
    let mut data = Vec::new();
    let mut data_entries = Vec::new();
    let mut data_blobs: Vec<Vec<u8>> = Vec::new();

    let write_dir_header = |out: &mut Vec<u8>, ids: usize| {
        push_u32(out, 0); // Characteristics
        push_u32(out, 0); // TimeDateStamp
        push_u16(out, 0); // MajorVersion
        push_u16(out, 0); // MinorVersion
        push_u16(out, 0); // NumberOfNamedEntries
        push_u16(out, ids as u16); // NumberOfIdEntries
    };

    // 1) Root directory (types 3 = RT_ICON and 14 = RT_GROUP_ICON, ascending).
    write_dir_header(&mut data, 2);
    let type3_entry_pos = data.len();
    push_u32(&mut data, 3);
    push_u32(&mut data, 0); // patched below
    let type14_entry_pos = data.len();
    push_u32(&mut data, 14);
    push_u32(&mut data, 0); // patched below

    // 2) Type 3 directory: N image IDs 1..=N (ascending).
    let type3_offset = data.len();
    write_dir_header(&mut data, images.len());
    let type3_entries_pos = data.len();
    for index in 0..images.len() {
        push_u32(&mut data, (index + 1) as u32);
        push_u32(&mut data, 0); // patched below
    }

    // 3) Type 14 directory: group ID 1.
    let type14_offset = data.len();
    write_dir_header(&mut data, 1);
    let type14_entry_pos2 = data.len();
    push_u32(&mut data, 1);
    push_u32(&mut data, 0); // patched below

    // Patch root entries now.
    data[type3_entry_pos + 4..type3_entry_pos + 8]
        .copy_from_slice(&((type3_offset as u32) | 0x8000_0000).to_le_bytes());
    data[type14_entry_pos + 4..type14_entry_pos + 8]
        .copy_from_slice(&((type14_offset as u32) | 0x8000_0000).to_le_bytes());

    // 4) Per-image language subdirectories + leaf data entries (allocated later).
    let mut image_id_dir_offsets = Vec::new();
    for (index, _image) in images.iter().enumerate() {
        let dir_offset = data.len();
        write_dir_header(&mut data, 1);
        push_u32(&mut data, 0); // Language ID neutral
        push_u32(&mut data, 0); // patched with data entry offset
        image_id_dir_offsets.push((dir_offset, index));

        let entry_in_type3 = type3_entries_pos + index * 8 + 4;
        data[entry_in_type3..entry_in_type3 + 4]
            .copy_from_slice(&((dir_offset as u32) | 0x8000_0000).to_le_bytes());
    }

    let group_id_dir_offset = data.len();
    write_dir_header(&mut data, 1);
    push_u32(&mut data, 0); // Language ID neutral
    push_u32(&mut data, 0); // patched with group data entry offset
    data[type14_entry_pos2 + 4..type14_entry_pos2 + 8]
        .copy_from_slice(&((group_id_dir_offset as u32) | 0x8000_0000).to_le_bytes());

    // Align to 8 bytes before data entries.
    let aligned = align_up(data.len(), 8);
    data.resize(aligned, 0);

    // 5) Data entries for every icon image, then one for the group icon.
    for (index, image) in images.iter().enumerate() {
        let entry_offset = data.len();
        data_entries.push((entry_offset, image.bytes.len()));
        data_blobs.push(image.bytes.clone());
        push_u32(&mut data, 0); // OffsetToData (RVA filled via relocation)
        push_u32(&mut data, image.bytes.len() as u32);
        push_u32(&mut data, 0); // CodePage
        push_u32(&mut data, 0); // Reserved

        let (dir_off, _) = image_id_dir_offsets[index];
        data[dir_off + 16 + 4..dir_off + 16 + 8]
            .copy_from_slice(&(entry_offset as u32).to_le_bytes());
    }

    let mut group = Vec::new();
    push_u16(&mut group, 0); // Reserved
    push_u16(&mut group, 1); // Resource type = icon
    push_u16(&mut group, images.len() as u16);
    for (index, image) in images.iter().enumerate() {
        group.push(image.width);
        group.push(image.height);
        group.push(image.colors);
        group.push(0);
        push_u16(&mut group, image.planes);
        push_u16(&mut group, image.bit_count);
        push_u32(&mut group, image.bytes.len() as u32);
        push_u16(&mut group, (index + 1) as u16);
    }

    let group_data_entry_offset = data.len();
    data_entries.push((group_data_entry_offset, group.len()));
    data_blobs.push(group.clone());
    push_u32(&mut data, 0);
    push_u32(&mut data, group.len() as u32);
    push_u32(&mut data, 0);
    push_u32(&mut data, 0);
    data[group_id_dir_offset + 16 + 4..group_id_dir_offset + 16 + 8]
        .copy_from_slice(&(group_data_entry_offset as u32).to_le_bytes());

    // 6) Append raw resource bytes after an 8-byte alignment gap.
    let mut cursor = align_up(data.len(), 8);
    data.resize(cursor, 0);
    let mut data_rvas = Vec::with_capacity(data_blobs.len());
    for blob in &data_blobs {
        data_rvas.push(cursor as u32);
        data.extend_from_slice(blob);
        cursor = align_up(data.len(), 8);
        data.resize(cursor, 0);
    }
    // Patch the OffsetToData placeholder for linkers that read raw addends too,
    // and emit ADDR32NB relocations so the linker supplies the image RVA.
    for (index, (entry_offset, _)) in data_entries.iter().enumerate() {
        data[*entry_offset..*entry_offset + 4].copy_from_slice(&data_rvas[index].to_le_bytes());
    }

    DirectoryLayout { data, data_entries }
}

fn build_coff(section_data: &[u8], reloc_offsets: &[usize]) -> Vec<u8> {
    let section_count: u16 = 1;
    let header_size = 20 + 40; // file header + one section header
    let raw_size = align_up(section_data.len(), 8);
    let reloc_table_offset = header_size + raw_size;
    let reloc_table_size = reloc_offsets.len() * 10;
    let symbol_table_offset = reloc_table_offset + reloc_table_size;
    // 2 symbols (main + 1 aux entry), followed by 4-byte string table size.
    let symbol_count: u32 = 2;

    let mut out = Vec::new();
    // IMAGE_FILE_HEADER
    push_u16(&mut out, 0x8664); // Machine: x86-64
    push_u16(&mut out, section_count);
    push_u32(&mut out, 0); // TimeDateStamp
    push_u32(&mut out, symbol_table_offset as u32);
    push_u32(&mut out, symbol_count);
    push_u16(&mut out, 0); // SizeOfOptionalHeader
    push_u16(&mut out, 0); // Characteristics

    // IMAGE_SECTION_HEADER (.rsrc)
    let mut name = [0u8; 8];
    name[..5].copy_from_slice(b".rsrc");
    out.extend_from_slice(&name);
    push_u32(&mut out, 0); // VirtualSize
    push_u32(&mut out, 0); // VirtualAddress
    push_u32(&mut out, raw_size as u32);
    push_u32(&mut out, header_size as u32); // PointerToRawData
    push_u32(&mut out, reloc_table_offset as u32); // PointerToRelocations
    push_u32(&mut out, 0); // PointerToLinenumbers
    push_u16(&mut out, reloc_offsets.len() as u16);
    push_u16(&mut out, 0); // NumberOfLinenumbers
    push_u32(&mut out, 0x4000_0040); // CNT_INITIALIZED_DATA | MEM_READ

    out.extend_from_slice(section_data);
    out.resize(header_size + raw_size, 0);

    // Relocations: IMAGE_REL_AMD64_ADDR32NB = 0x0003, symbol index 0.
    for offset in reloc_offsets {
        push_u32(&mut out, *offset as u32);
        push_u32(&mut out, 0);
        push_u16(&mut out, 0x0003);
    }

    // Symbol 0: section symbol `.rsrc`
    let mut sym_name = [0u8; 8];
    sym_name[..5].copy_from_slice(b".rsrc");
    out.extend_from_slice(&sym_name);
    push_u32(&mut out, 0); // Value
    push_u16(&mut out, 1); // SectionNumber
    push_u16(&mut out, 0); // Type
    out.push(3); // StorageClass = IMAGE_SYM_CLASS_SECTION
    out.push(1); // NumberOfAuxSymbols = 1

    // Aux symbol: Section definition
    push_u32(&mut out, raw_size as u32); // Length
    push_u16(&mut out, reloc_offsets.len() as u16);
    push_u16(&mut out, 0); // NumberOfLinenumbers
    push_u32(&mut out, 0); // CheckSum
    push_u16(&mut out, 0); // Number
    out.push(0); // Selection
    out.push(0); // Reserved
    push_u16(&mut out, 0); // HighNumber

    // String table (empty beyond its 4-byte length).
    push_u32(&mut out, 4);
    out
}

fn main() {
    println!("cargo:rerun-if-env-changed=FERRITE_BUILD_VERSION");
    let build_version = env::var("FERRITE_BUILD_VERSION")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.1.0".to_owned()));
    println!("cargo:rustc-env=FERRITE_BUILD_VERSION={build_version}");
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    println!("cargo:rerun-if-changed=../../assets/icon.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if target_os != "windows" || target_arch != "x86_64" {
        return;
    }
    let manifest_dir = env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let ico_path = Path::new(&manifest_dir).join("../../assets/icon.ico");
    let Ok(ico_bytes) = fs::read(&ico_path) else {
        eprintln!("ferrite-app build.rs: cannot read {}", ico_path.display());
        return;
    };
    let images = parse_ico(&ico_bytes);
    if images.is_empty() {
        eprintln!("ferrite-app build.rs: icon.ico has no entries");
        return;
    }
    let section = build_resource_section(&images);
    let reloc_offsets: Vec<usize> = section.data_entries.iter().map(|(off, _)| *off).collect();
    let coff = build_coff(&section.data, &reloc_offsets);

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap_or_else(|_| ".".to_owned()));
    let obj_path = out_dir.join("ferrite_icon_resource.o");
    if let Err(err) = fs::write(&obj_path, coff) {
        eprintln!("ferrite-app build.rs: failed to write icon resource object: {err}");
        return;
    }
    println!("cargo:rustc-link-arg={}", obj_path.display());
}
