fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../assets/pyrust-icon.png");
    println!("cargo:rerun-if-changed=../../assets/pyrust.ico");

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/pyrust.ico");
        res.set("ProductName", "PyRust IDE");
        res.set("FileDescription", "PyRust - Native Rust Python IDE");
        res.set("OriginalFilename", "pyrust.exe");
        res.set("InternalName", "pyrust");
        res.set("LegalCopyright", "Copyright (c) Parsa Ashrafi");
        res.compile().expect("failed to compile Windows resources");
    }
}
