//! A kitty image larger than one frame, end to end: a program in a terminal transmits it, the
//! window's follower sees the placement, and the pixels come over the socket in chunks.
mod common;

use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use serde_json::json;
use seyal_client::{
    Client,
    screen_client::{ImageFetch, ScreenFollower},
};
use seyal_core::{runtime::Runtime, server};
use seyal_protocol::{
    limits::IMAGE_CHUNK_BYTES,
    screen_sync::{b64_encode, fetch_image},
};

fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("never saw {what}");
}

/// The kitty escape sequences that transmit and place a W x H RGB image (24-bit), chunked as the
/// protocol asks (at most 4096 payload bytes each).
fn kitty(w: usize, h: usize, rgb: &[u8]) -> Vec<u8> {
    let payload = b64_encode(rgb);
    let pieces: Vec<&[u8]> = payload.as_bytes().chunks(4096).collect();
    let mut out = Vec::new();
    for (i, p) in pieces.iter().enumerate() {
        let more = u8::from(i + 1 < pieces.len());
        let keys = if i == 0 {
            format!("a=T,f=24,s={w},v={h},q=2,m={more}")
        } else {
            format!("m={more}")
        };
        out.extend_from_slice(format!("\x1b_G{keys};").as_bytes());
        out.extend_from_slice(p);
        out.extend_from_slice(b"\x1b\\");
    }
    out
}

#[test]
fn a_large_image_reaches_the_window_in_chunks_each_within_the_screen_budget() {
    let (w, h) = (1000usize, 900usize); // 3.6 MB of RGBA: four chunks
    let rgb: Vec<u8> = (0..w * h)
        .flat_map(|i| [(i % w) as u8, (i / w) as u8, ((i % w) + (i / w)) as u8])
        .collect();
    let file = common::unique_dir("img-chunks").join("image.kitty");
    std::fs::write(&file, kitty(w, h, &rgb)).unwrap();

    let rt = Runtime::new();
    let sock = common::unique_socket("img-chunks");
    let (r, s) = (rt.clone(), sock.clone());
    thread::spawn(move || server::serve_with(r, &s, &[]).unwrap());
    common::wait_ready(&sock);
    let id = rt
        .call(
            "session.create",
            json!({"argv": ["/bin/sh", "-i"], "cols": 120, "rows": 60}),
        )
        .unwrap()["session"]
        .as_str()
        .unwrap()
        .to_owned();
    rt.call(
        "session.resize",
        json!({"session": id, "cols": 120, "rows": 60, "cell_w": 8, "cell_h": 16}),
    )
    .unwrap();

    let path = sock.clone();
    let follower = ScreenFollower::start(move || Client::connect(&path), || {});
    follower.follow(vec![id.clone()]);
    rt.call(
        "session.type_text",
        json!({"session": id, "text": format!("cat '{}'\n", file.display())}),
    )
    .unwrap();
    let p = wait_for("the placement", || {
        follower.held(&id)?.screen.images.first().copied()
    });
    assert_eq!((p.width, p.height), (w as u32, h as u32));

    // The window's own fetch (chunked) delivers it whole.
    let image = wait_for("the pixels", || {
        match follower.image(&id, p.id, p.generation) {
            ImageFetch::Ready(i) => Some(i),
            ImageFetch::Pending => None,
            ImageFetch::Failed => panic!("the image fetch failed"),
        }
    });
    assert_eq!((image.width as usize, image.height as usize), (w, h));
    assert_eq!(image.rgba.len(), w * h * 4);
    for (i, px) in image.rgba.chunks(4).enumerate().step_by(997) {
        let (x, y) = (i % w, i / w);
        assert_eq!(px, [x as u8, y as u8, (x + y) as u8, 255], "pixel {x},{y}");
    }

    // And by hand: every reply is within the screen budget, and it took several of them.
    let mut c = Client::connect(&sock).unwrap();
    let calls = Mutex::new(0usize);
    let sizes = Arc::new(Mutex::new(vec![]));
    let again = fetch_image(
        &mut |params| {
            *calls.lock().unwrap() += 1;
            let v = c.call("screen.image", params).map_err(|e| e.to_string())?;
            sizes.lock().unwrap().push(v.to_string().len());
            Ok(v)
        },
        &id,
        p.id,
    )
    .unwrap();
    assert_eq!(again.rgba, image.rgba);
    assert_eq!(
        *calls.lock().unwrap(),
        (w * h * 4).div_ceil(IMAGE_CHUNK_BYTES)
    );
    assert!(*calls.lock().unwrap() >= 4);
    let max = *sizes.lock().unwrap().iter().max().unwrap();
    assert!(
        max < seyal_protocol::limits::SCREEN_FRAME_BYTES,
        "largest reply {max}"
    );
    println!(
        "image {w}x{h}: {} chunk replies, largest {max} bytes",
        calls.lock().unwrap()
    );
}
