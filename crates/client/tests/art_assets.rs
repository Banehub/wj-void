//! Task 1 contract: the four bundled sprites decode at their spec sizes and
//! the three transparent ones actually carry an alpha channel.

use std::path::PathBuf;

fn decoded(name: &str) -> image::DynamicImage {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("assets/art")
        .join(name);
    image::ImageReader::open(path)
        .expect("sprite file present")
        .decode()
        .expect("sprite decodes as PNG")
}

#[test]
fn login_hero_is_1024_square_with_alpha() {
    let img = decoded("login_hero.png");
    assert_eq!((img.width(), img.height()), (1024, 1024));
    assert!(img.color().has_alpha());
}

#[test]
fn tentacle_curl_is_512_square_with_alpha() {
    let img = decoded("tentacle_curl.png");
    assert_eq!((img.width(), img.height()), (512, 512));
    assert!(img.color().has_alpha());
}

#[test]
fn eye_open_is_512x288_with_alpha() {
    let img = decoded("eye_open.png");
    assert_eq!((img.width(), img.height()), (512, 288));
    assert!(img.color().has_alpha());
}

#[test]
fn starfield_is_opaque_1024_square() {
    let img = decoded("starfield.png");
    assert_eq!((img.width(), img.height()), (1024, 1024));
    // Opaque contract: every pixel fully covers whatever sits behind it.
    let rgba = img.as_rgba8().expect("decodes to RGBA");
    assert!(rgba.pixels().all(|p| p[3] == 255));
}

#[test]
fn nebula_is_opaque_1024_square() {
    let img = decoded("nebula.png");
    assert_eq!((img.width(), img.height()), (1024, 1024));
    // Same opaque contract as the starfield: it is a backdrop layer, not an
    // overlay, so partial alpha would bleed the window fill through.
    let rgba = img.as_rgba8().expect("decodes to RGBA");
    assert!(rgba.pixels().all(|p| p[3] == 255));
}
