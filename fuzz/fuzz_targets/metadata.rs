#![no_main]

use arcad::sharing::metadata::codec::{decode_message, MetadataMessage};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(message) = decode_message(data) {
        if let MetadataMessage::Data { total_size, .. } = &message {
            if let Ok(mut assembler) = arcad::sharing::metadata::MetadataAssembler::new(*total_size)
            {
                let _ = assembler.insert_message(&message);
                let _ = assembler.finalize(&[0u8; 20]);
            }
        }
    }
    let _ = arcad::sharing::metadata::parse_info_dict(data, [0u8; 20]);
    let text = String::from_utf8_lossy(data);
    let _ = arcad::metainfo::normalize_path(&text);
});
