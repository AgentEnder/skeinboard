//! The drawings the app ships with: the kit's usual set, and the ones it leaves out.

use std::borrow::Cow;

use gpui::component::Icon;
use gpui::{AssetSource, SharedString};

/// From Lucide, under the ISC license.
const FUNNEL: (&str, &[u8]) = ("icons/funnel.svg", include_bytes!("drawings/funnel.svg"));

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        if path == FUNNEL.0 {
            return Ok(Some(FUNNEL.1.into()));
        }
        gpui::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        gpui::assets::Assets.list(path)
    }
}

pub fn funnel() -> Icon {
    Icon::empty().path(FUNNEL.0)
}
