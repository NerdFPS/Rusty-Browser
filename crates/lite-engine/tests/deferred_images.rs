//! Remote images without a declared size, as the window loads them: in the
//! background, with a new layout once the size is known. In a file of its own
//! because deferred mode is global.

use std::io::{Read, Write};
use std::net::TcpListener;

use lite_engine::paint::{self, paint::PaintCommand};
use lite_engine::{layout_source, PageSource, RenderedPage};

fn serve(png: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("local port");
    let address = listener.local_addr().expect("address");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.expect("connection");
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                png.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&png);
        }
    });
    format!("http://{address}/")
}

fn image_size(page: &RenderedPage) -> Option<(f32, f32)> {
    page.commands.iter().find_map(|c| match c {
        PaintCommand::Image { w, h, .. } => Some((*w, *h)),
        _ => None,
    })
}

#[test]
fn unsized_image_is_requested_and_then_laid_out_once() {
    let base_url = serve(paint::png::encode(30, 20, &[200; 30 * 20 * 4]));
    paint::image::set_deferred(true);
    let layout = || {
        layout_source(
            &PageSource {
                html: "<body><img src='a.png'><p>texto</p>",
                base_url: &base_url,
                fetch_css: &|_| None,
            },
            800,
        )
    };

    assert_eq!(image_size(&layout()), Some((0.0, 0.0)));
    let requests = paint::image::take_requests();
    assert_eq!(requests.len(), 1, "requested although nothing is painted");
    assert!(paint::image::fulfil(&requests[0]));
    assert!(paint::image::take_size_wanted(requests[0].key));

    assert_eq!(image_size(&layout()), Some((30.0, 20.0)));
    assert!(paint::image::take_requests().is_empty());

    // An eviction and a reload keep the size: no other layout.
    paint::image::set_image_cache_budget(0);
    paint::image::set_image_cache_budget(1 << 20);
    paint::image::fulfil(&requests[0]);
    assert!(!paint::image::take_size_wanted(requests[0].key));
    assert_eq!(image_size(&layout()), Some((30.0, 20.0)));
}
