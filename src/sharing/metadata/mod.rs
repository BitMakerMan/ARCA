#![allow(dead_code, unused_imports)]

pub mod assemble;
pub mod codec;
pub mod fetch;
pub mod input;
pub mod provisional;
pub mod stats;

pub use assemble::MetadataAssembler;
pub use codec::{
    decode_message, encode_data, encode_reject, encode_request, MetadataMessage, MAX_BENCODE_DEPTH,
    MAX_METADATA_SIZE, MAX_PIECES, METADATA_PIECE_SIZE,
};
pub use fetch::{
    fetch_metadata, fetch_metadata_from_endpoints, LOCAL_UT_METADATA_ID, MAX_IN_FLIGHT_PIECES,
    MAX_METADATA_PEERS, MAX_PIECE_RETRIES, METADATA_FETCH_DEADLINE,
};
pub use input::parse_info_hash;
pub use provisional::{parse_info_dict, ProvisionalItem};
pub use stats::{MetadataStats, MetadataStatsSnapshot};
