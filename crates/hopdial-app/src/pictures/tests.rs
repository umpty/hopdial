use super::*;
use crate::model::tests::Stand;
use hopdial_lab::Behaviour;
use std::time::Instant;

/// Pictures of channels as they come: wide, high, and with nothing around them.
pub(crate) fn logos(lab: &hopdial_lab::Lab) {
    for (name, width, height, colour) in [
        ("one.nl", 300, 120, [230, 90, 20]),
        ("two.nl", 200, 260, [40, 120, 220]),
        ("news.ar", 256, 256, [190, 30, 60]),
    ] {
        let picture = RgbaImage::from_fn(width, height, |x, y| {
            let (x, y) = (
                f64::from(x) / f64::from(width) * 2.0 - 1.0,
                f64::from(y) / f64::from(height) * 2.0 - 1.0,
            );
            let far = x * x + y * y;
            let [red, green, blue] = if far < 0.2 { [255; 3] } else { colour };
            image::Rgba([red, green, blue, if far < 1.0 { 255 } else { 0 }])
        });
        let mut bytes = Cursor::new(Vec::new());
        picture.write_to(&mut bytes, ImageFormat::Png).unwrap();
        lab.file(&format!("/logo/{name}.png"), bytes.into_inner());
    }
}

fn packed(width: u32, height: u32, format: ImageFormat) -> Vec<u8> {
    let picture = RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255]));
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(picture)
        .into_rgb8()
        .write_to(&mut bytes, format)
        .unwrap();
    bytes.into_inner()
}

#[test]
fn unpacks_every_common_form_and_keeps_its_proportions() {
    for format in [
        ImageFormat::Png,
        ImageFormat::Jpeg,
        ImageFormat::Gif,
        ImageFormat::WebP,
    ] {
        let picture = unpack(&packed(400, 100, format)).unwrap();
        assert_eq!((picture.width(), picture.height()), (64, 16), "{format:?}");
        let [red, green, blue, seen] = picture.get_pixel(30, 8).0;
        assert!(red > 180 && green < 60 && blue < 60 && seen == 255);
    }
    assert_eq!(
        unpack(&packed(20, 10, ImageFormat::Png)).unwrap().width(),
        20
    );
}

#[test]
fn a_picture_that_is_none_is_refused() {
    assert!(unpack(b"").is_none());
    assert!(unpack(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>").is_none());
    let mut half = packed(300, 300, ImageFormat::Png);
    half.truncate(half.len() / 2);
    let _ = unpack(&half);
    // It says that it has 60,000 pixels on each side, which would be 14 GB.
    let mut bomb = packed(2, 2, ImageFormat::Png);
    bomb[16..24].copy_from_slice(&[0, 0, 0xea, 0x60, 0, 0, 0xea, 0x60]);
    assert!(unpack(&bomb).is_none());
}

proptest::proptest! {
    #[test]
    fn never_fails_on_a_changed_picture(place in 0_usize..400, value: u8, kind in 0_usize..4) {
        let format = [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Gif, ImageFormat::WebP][kind];
        let mut bytes = packed(80, 30, format);
        let place = place % bytes.len();
        bytes[place] = value;
        let _ = unpack(&bytes);
    }
}

fn until(stand: &mut Stand, what: &str, mut is_so: impl FnMut(&mut Pictures) -> bool) {
    let context = egui::Context::default();
    let start = Instant::now();
    while !is_so(&mut stand.model.pictures) {
        assert!(start.elapsed() < Duration::from_secs(30), "never: {what}");
        stand.model.pictures.tick(&context);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_picture_is_fetched_once_and_kept() {
    let mut stand = Stand::new();
    stand
        .lab
        .file("/logo.png", packed(300, 200, ImageFormat::Png));
    stand.lab.stream("/none.png", Behaviour::Status(404));
    let address = |stand: &Stand, path: &str| Address::new(&stand.lab.address(path)).unwrap();
    let (logo, none) = (address(&stand, "/logo.png"), address(&stand, "/none.png"));
    for _ in 0..2 {
        let logo = logo.clone();
        until(&mut stand, "the picture", move |pictures| {
            pictures.get(1, &logo, || Reach::Anywhere).is_some()
        });
        until(&mut stand, "there is none", |pictures| {
            pictures.get(1, &none, || Reach::Anywhere);
            matches!(
                pictures.known.get(&key(1, none.reveal())),
                Some(Known::Nothing)
            )
        });
        stand.restart();
    }
    let asked = stand.lab.asked();
    let count = |path: &str| asked.iter().filter(|line| line.contains(path)).count();
    assert_eq!(count("/logo.png"), 1, "the second time it was on the disk");
    // What a list of the internet names does not lead home.
    let other = address(&stand, "/logo.png?2");
    until(&mut stand, "it is refused", |pictures| {
        pictures.get(1, &other, || Reach::Internet);
        matches!(
            pictures.known.get(&key(1, other.reveal())),
            Some(Known::Nothing)
        )
    });
    assert_eq!(stand.lab.asked().len(), asked.len());
}

#[test]
fn scrolling_past_thousands_fetches_only_the_last_ones() {
    let mut stand = Stand::new();
    for number in 0..5_000 {
        let address = Address::new(&stand.lab.address(&format!("/{number}.png"))).unwrap();
        stand.model.pictures.get(1, &address, || Reach::Anywhere);
    }
    assert_eq!(stand.model.pictures.waiting.len(), MOST_WAITING);
    until(&mut stand, "all are done", |pictures| {
        pictures.busy == 0 && pictures.waiting.is_empty()
    });
    assert!(stand.lab.asked().len() <= MOST_WAITING);
}
