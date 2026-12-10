fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/app.slint", config).expect("Slint build failed");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("ui/app.ico");
        res.set("FileDescription", "Світло — графік відключень");
        res.set("ProductName", "Світло");
        res.compile().expect("resource compile failed");
    }
}
