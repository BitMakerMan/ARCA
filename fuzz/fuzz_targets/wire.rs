#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = arcad::sharing::transport::wire::parse_handshake(data);
    let _ = arcad::sharing::transport::wire::decode_frame(data);

    let split = data.len() / 2;
    let (left, right) = data.split_at(split);
    let _ = arcad::discovery::pex::parse_message(left);
    let _ = arcad::discovery::pex::parse_message(right);

    let message = arcad::discovery::pex::PeerMessage {
        id: left.first().copied().unwrap_or(20),
        payload: right.to_vec(),
    };
    let _ = arcad::discovery::pex::decode_extended_message(&message);
    let _ = arcad::discovery::pex::decode_extension_handshake(right);
    let _ = arcad::discovery::pex::decode_ut_pex(right);
});
