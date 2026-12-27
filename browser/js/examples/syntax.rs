use std::process::ExitCode;

use hxweb_js::Vm;

fn main() -> ExitCode {
    let mut code = ExitCode::SUCCESS;
    for path in std::env::args().skip(1) {
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut vm: Vm<()> = Vm::new(&mut ());
        if let Err(error) = vm.module(&mut (), &text) {
            println!("{path}: {}", vm.describe(&mut (), &error));
            code = ExitCode::FAILURE;
        }
    }
    code
}
