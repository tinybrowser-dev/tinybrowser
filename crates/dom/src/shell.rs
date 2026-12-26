#[derive(Default, Debug, Clone, Copy, PartialEq)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReducedMotionPreference {
    #[default]
    NoPreference,
    Reduce,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContrastPreference {
    #[default]
    NoPreference,
    More,
    Less,
    Custom,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReducedTransparencyPreference {
    #[default]
    NoPreference,
    Reduce,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerAccuracy {
    None,
    Coarse,
    Fine,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointerOverrides {
    pub accuracy: Option<PointerAccuracy>,
    pub can_hover: Option<bool>,
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaOverrides {
    pub prefers_contrast: ContrastPreference,
    pub prefers_reduced_motion: ReducedMotionPreference,
    pub prefers_reduced_transparency: ReducedTransparencyPreference,
    pub primary_pointer: PointerOverrides,
    pub all_pointers: PointerOverrides,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Viewport {
    pub color_scheme: ColorScheme,
    pub media_overrides: MediaOverrides,
    pub window_size: (u32, u32),
    pub layout_size: Option<(f32, f32)>,
    pub hidpi_scale: f32,
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            window_size: (0, 0),
            layout_size: None,
            hidpi_scale: 1.0,
            zoom: 1.0,
            color_scheme: ColorScheme::Light,
            media_overrides: MediaOverrides::default(),
        }
    }
}

impl Viewport {
    #[must_use]
    pub fn new(
        physical_width: u32,
        physical_height: u32,
        scale_factor: f32,
        color_scheme: ColorScheme,
    ) -> Self {
        Self {
            window_size: (physical_width, physical_height),
            layout_size: None,
            hidpi_scale: scale_factor,
            zoom: 1.0,
            color_scheme,
            media_overrides: MediaOverrides::default(),
        }
    }

    #[must_use]
    pub fn with_layout_size(mut self, width: f32, height: f32) -> Self {
        self.layout_size = Some((width, height));
        self
    }

    #[must_use]
    pub fn with_media_overrides(mut self, media_overrides: MediaOverrides) -> Self {
        self.media_overrides = media_overrides;
        self
    }

    #[must_use]
    pub fn scale(&self) -> f32 {
        self.hidpi_scale * self.zoom
    }

    #[must_use]
    pub fn scale_f64(&self) -> f64 {
        f64::from(self.scale())
    }

    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        reason = "viewport dimensions fit within f32 exact integer range"
    )]
    pub fn logical_size(&self) -> (f32, f32) {
        if let Some(size) = self.layout_size {
            return size;
        }
        let scale = self.scale();
        (
            self.window_size.0 as f32 / scale,
            self.window_size.1 as f32 / scale,
        )
    }

    pub fn set_hidpi_scale(&mut self, scale: f32) {
        self.hidpi_scale = scale;
    }

    #[must_use]
    pub fn zoom(&self) -> f32 {
        self.zoom
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom;
    }

    pub fn zoom_by(&mut self, zoom: f32) {
        self.zoom += zoom;
    }

    pub fn zoom_mut(&mut self) -> &mut f32 {
        &mut self.zoom
    }
}
