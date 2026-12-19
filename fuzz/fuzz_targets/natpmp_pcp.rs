#![no_main]

use arcad::sharing::reachability::mapping::PortProtocol;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = arcad::sharing::reachability::natpmp::parse_map_response(data, PortProtocol::Tcp);
    let _ = arcad::sharing::reachability::natpmp::parse_map_response(data, PortProtocol::Udp);
    let _ = arcad::sharing::reachability::natpmp::parse_external_response(data);
    let nonce = [0x42u8; 12];
    let _ = arcad::sharing::reachability::pcp::parse_map_response(data, &nonce, 6881);
    let _ = arcad::sharing::reachability::pcp::parse_delete_response(data, &nonce, 6881);
});
