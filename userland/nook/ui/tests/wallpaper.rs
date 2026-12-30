use hxdraw::{Color, ImageMut};
use hximage::Bitmap;
use nook_ui::wallpaper::{WALLPAPERS, Wallpaper, cover};

const DIRECTORY: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../wallpapers/");
const RED: u32 = 0xffff_0000;
const BLUE: u32 = 0xff00_00ff;

fn shown(picture: &Bitmap, width: u32, height: u32) -> Vec<u32> {
    let mut pixels = vec![0; (width * height) as usize];
    let mut image = ImageMut::new(&mut pixels, width, height, width as usize).unwrap();
    cover(&mut image, picture).unwrap();
    pixels
}

#[test]
fn every_wallpaper_has_its_picture_and_preview() {
    for wallpaper in WALLPAPERS {
        for (path, least) in [(wallpaper.path(), 1920), (wallpaper.preview_path(), 320)] {
            let file = path.strip_prefix("/usr/share/nook/wallpapers/").unwrap();
            let bytes = std::fs::read(format!("{DIRECTORY}{file}")).unwrap();
            let picture = hximage::decode(&bytes).unwrap();
            assert!(picture.width >= least, "{file}");
            assert_eq!(picture.width * 5, picture.height * 8, "{file}");
        }
    }
}

#[test]
fn a_wallpaper_fills_screens_of_any_shape() {
    let bytes = std::fs::read(format!("{DIRECTORY}previews/great-wave.jpg")).unwrap();
    let picture = hximage::decode(&bytes).unwrap();
    for (width, height) in [(320, 200), (300, 90), (90, 300), (1, 1), (161, 101)] {
        let pixels = shown(&picture, width, height);
        assert!(pixels.iter().all(|&p| Color(p).is_opaque()), "{width}x{height}");
    }
}

#[test]
fn the_middle_of_a_wide_picture_stays_in_sight() {
    let row = [RED, BLUE, BLUE, RED];
    let picture = Bitmap {
        width: 4,
        height: 2,
        pixels: [row, row].concat(),
    };
    assert_eq!(shown(&picture, 2, 2), [BLUE; 4]);
}

#[test]
fn names_are_found_in_any_case_and_old_ones_are_not() {
    assert_eq!(Wallpaper::named("Graphite"), Some(WALLPAPERS[1]));
    assert_eq!(Wallpaper::named("Hills"), None);
}
