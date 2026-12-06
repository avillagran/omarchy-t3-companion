use fltk_omarchy::{platform, theme, toml};

pub fn apply() -> Result<(), Box<dyn std::error::Error>> {
    let folder = platform::dirs::app_cache("dev.t3.bench.omarchy.fltk");
    std::fs::create_dir_all(&folder)?;
    let font = folder.join("Inter-Regular-4.1.ttf");
    if !font.exists() {
        std::fs::write(&font, include_bytes!("../assets/Inter-Regular.ttf"))?;
    }
    fltk::app::App::default().load_font(font)?;
    let mut t = theme::Theme::from_tables(
        "T3 sidebar",
        &toml::parse(include_str!("../assets/t3-colors.toml")),
        &toml::parse("[font]\nbase-size=14\n[spacing]\npanel-gap=4\n"),
        16,
        0,
    );
    t.font_family = "Inter".into();
    t.controls.normal.fill_alpha = 0.10;
    t.controls.normal.color = theme::Rgb(0xd18b20);
    t.controls.normal.border_width = 0;
    t.controls.focus.border_width = 0;
    theme::set(t);
    Ok(())
}
