use std::io::Write;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    for path in std::env::args().skip(1) {
        let Ok(data) = std::fs::read(&path) else {
            return ExitCode::FAILURE;
        };
        let started = Instant::now();
        match hxweb_image::decode(&data) {
            Ok(image) => {
                eprintln!("{path}: {}x{} in {:?}", image.width, image.height, started.elapsed());
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_le_bytes()).collect();
                let written = std::fs::File::create(format!("{path}.bgra")).and_then(|mut f| f.write_all(&bytes));
                if written.is_err() {
                    return ExitCode::FAILURE;
                }
            }
            Err(error) => eprintln!("{path}: {error:?}"),
        }
    }
    ExitCode::SUCCESS
}
