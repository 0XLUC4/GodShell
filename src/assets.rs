//! Files built into the program: the logo and icons of GodShell, then those of the components.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

macro_rules! embedded {
    ($($name:literal),* $(,)?) => {
        fn own(path: &str) -> Option<&'static [u8]> {
            match path {
                "godshell/logo.png" => Some(include_bytes!("../assets/logo.png")),
                $(concat!("godshell/", $name, ".svg") => {
                    Some(include_bytes!(concat!("../assets/icons/", $name, ".svg")))
                })*
                _ => None,
            }
        }
    };
}

embedded!(
    "copy",
    "loader-circle",
    "minus",
    "moon",
    "plus",
    "square",
    "sun",
    "terminal",
    "x",
);

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match own(path) {
            Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
