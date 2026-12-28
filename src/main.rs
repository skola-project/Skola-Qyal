fn main() {
    if let Err(err) = skola_qyal::run() {
        eprintln!("skola-qyal: {err}");
        std::process::exit(1);
    }
}
