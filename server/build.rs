//! Lets the server compile before the UI has been built.

fn main() {
    let folder = "../web/dist/shelfcast/browser";
    std::fs::create_dir_all(folder).expect("cannot create the folder of the UI");
    println!("cargo:rerun-if-changed={folder}");
    println!("cargo:rerun-if-changed=migrations");
}
