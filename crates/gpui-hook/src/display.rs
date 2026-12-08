use std::cell::Cell;
use std::time::Duration;

use gpui::{Bounds, DisplayId, Pixels, PlatformDisplay, Point, Size};

/// A display the size of the host's client area, the only screen the overlay knows.
#[derive(Debug)]
pub(crate) struct HookDisplay {
    size: Cell<Size<Pixels>>,
}

impl HookDisplay {
    pub(crate) fn new(size: Size<Pixels>) -> Self {
        Self { size: Cell::new(size) }
    }

    pub(crate) fn set_size(&self, size: Size<Pixels>) {
        self.size.set(size);
    }
}

impl PlatformDisplay for HookDisplay {
    fn id(&self) -> DisplayId {
        DisplayId::new(1)
    }

    fn uuid(&self) -> anyhow::Result<uuid::Uuid> {
        Ok(uuid::Uuid::from_u128(0x6770_7569_686f_6f6b_0000_0000_0000_0001))
    }

    fn bounds(&self) -> Bounds<Pixels> {
        Bounds::new(Point::default(), self.size.get())
    }

    fn refresh_interval(&self) -> Option<Duration> {
        None
    }
}
