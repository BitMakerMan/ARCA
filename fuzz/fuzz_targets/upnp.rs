#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = arcad::sharing::reachability::upnp::parse_ssdp_location(data);
    let _ = arcad::sharing::reachability::upnp::parse_http_response(data);
    let text = String::from_utf8_lossy(data);
    let _ = arcad::sharing::reachability::upnp::parse_http_url(&text);
    let _ = arcad::sharing::reachability::upnp::find_service(&text);
    let _ = arcad::sharing::reachability::upnp::tag_text(&text, "controlURL");
});
