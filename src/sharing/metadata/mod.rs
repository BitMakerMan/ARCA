#![allow(dead_code, unused_imports)]

pub mod assemble;
pub mod codec;

pub use assemble::MetadataAssembler;
pub use codec::{
    decode_message, encode_data, encode_reject, encode_request, MetadataMessage, MAX_BENCODE_DEPTH,
    MAX_METADATA_SIZE, MAX_PIECES, METADATA_PIECE_SIZE,
};
