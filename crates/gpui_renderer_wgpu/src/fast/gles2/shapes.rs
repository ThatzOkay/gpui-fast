use bytemuck::{Pod, Zeroable};
use gpui::{BorderStyle, Bounds, Corners, Edges, Hsla, ScaledPixels};

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(super) struct Shape {
    pub size: [f32; 4],
    pub radii_x: [f32; 4],
    pub radii_y: [f32; 4],
    pub widths: [f32; 4],
    pub border: [f32; 4],
    pub mapping: [f32; 4],
}

pub(super) fn radii(corners: Corners<ScaledPixels>) -> [f32; 4] {
    [
        corners.top_left.0,
        corners.top_right.0,
        corners.bottom_right.0,
        corners.bottom_left.0,
    ]
}

impl Shape {
    pub fn border_regions(&self) -> Option<[[f32; 4]; 4]> {
        let [w, h, ..] = self.size;
        let left = self.radii_x[0].max(self.radii_x[3]).max(self.widths[3]) + 1.0;
        let right = w - self.radii_x[1].max(self.radii_x[2]).max(self.widths[1]) - 1.0;
        let top = self.radii_y[0].max(self.radii_y[1]).max(self.widths[0]) + 1.0;
        let bottom = h - self.radii_y[2].max(self.radii_y[3]).max(self.widths[2]) - 1.0;
        if right <= left || bottom <= top {
            return None;
        }
        Some([
            [0.0, 0.0, 1.0, top / h],
            [0.0, bottom / h, 1.0, (h - bottom) / h],
            [0.0, top / h, left / w, (bottom - top) / h],
            [right / w, top / h, (w - right) / w, (bottom - top) / h],
        ])
    }
    /// The interior and the four edge strips of `border_regions`, as fractions of the rectangle
    /// drawn with `uv`, which need not be the shape's own bounds (a clipped rounded group). The
    /// outer strips reach the rectangle's edges, so no pixel of it is dropped.
    pub fn trimmed_regions(&self, uv: [f32; 4]) -> Option<([f32; 4], [[f32; 4]; 4])> {
        let regions = self.border_regions()?;
        let fraction = |axis: usize, at: f32| {
            if at <= 0.0 {
                return 0.0;
            }
            if at >= 1.0 {
                return 1.0;
            }
            let start = self.mapping[axis + 2] + uv[axis] * self.mapping[axis];
            let span = (uv[axis + 2] * self.mapping[axis]).max(f32::MIN_POSITIVE);
            ((at * self.size[axis] - start) / span).clamp(0.0, 1.0)
        };
        let convert = |[x, y, w, h]: [f32; 4]| {
            let (left, top) = (fraction(0, x), fraction(1, y));
            let (right, bottom) = (fraction(0, x + w), fraction(1, y + h));
            [left, top, right - left, bottom - top]
        };
        let [top, bottom, left, right] = regions;
        let interior = [left[2], top[3], right[0] - left[2], bottom[1] - top[3]];
        Some((convert(interior), regions.map(convert)))
    }
    pub fn new(
        bounds: Bounds<ScaledPixels>,
        horizontal: [f32; 4],
        vertical: [f32; 4],
        widths: Edges<ScaledPixels>,
        color: Hsla,
        style: BorderStyle,
        uv: [f32; 4],
    ) -> Self {
        let size = [bounds.size.width.0.max(0.0), bounds.size.height.0.max(0.0)];
        let mut rx = horizontal.map(|r| r.max(0.0));
        let mut ry = vertical.map(|r| r.max(0.0));
        let mut scale = 1.0_f32;
        for (side, sum) in [
            (size[0], rx[0] + rx[1]),
            (size[0], rx[3] + rx[2]),
            (size[1], ry[0] + ry[3]),
            (size[1], ry[1] + ry[2]),
        ] {
            if sum > 0.0 {
                scale = scale.min(side / sum);
            }
        }
        rx = rx.map(|r| r * scale);
        ry = ry.map(|r| r * scale);
        let border = color.to_rgb();
        let mapping = [
            size[0] / uv[2].max(f32::MIN_POSITIVE),
            size[1] / uv[3].max(f32::MIN_POSITIVE),
        ];
        Self {
            size: [
                size[0],
                size[1],
                if style == BorderStyle::Dashed {
                    1.0
                } else {
                    0.0
                },
                0.0,
            ],
            radii_x: rx,
            radii_y: ry,
            widths: [
                widths.top.0.max(0.0),
                widths.right.0.max(0.0),
                widths.bottom.0.max(0.0),
                widths.left.0.max(0.0),
            ],
            border: [
                border.r * border.a,
                border.g * border.a,
                border.b * border.a,
                border.a,
            ],
            mapping: [
                mapping[0],
                mapping[1],
                -uv[0] * mapping[0],
                -uv[1] * mapping[1],
            ],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Shape;
    use gpui::{BorderStyle, Bounds, Edges, ScaledPixels, point, size, transparent_black};

    #[test]
    fn trimmed_regions_follow_the_drawn_rectangle() {
        let bounds = Bounds {
            origin: point(ScaledPixels(0.0), ScaledPixels(0.0)),
            size: size(ScaledPixels(100.0), ScaledPixels(80.0)),
        };
        // a sprite from an atlas: the tile's uv maps onto the whole shape
        let uv = [0.25, 0.5, 0.5, 0.25];
        let mut shape = Shape::new(
            bounds,
            [10.0; 4],
            [10.0; 4],
            Edges::default(),
            transparent_black(),
            BorderStyle::Solid,
            uv,
        );
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
        let (interior, _) = shape.trimmed_regions(uv).unwrap();
        assert!(near(interior, [0.11, 0.1375, 0.78, 0.725]), "{interior:?}");

        // a group cut off on the left: the rectangle starts 50 pixels into the shape
        shape.mapping = [50.0, 80.0, 50.0, 0.0];
        let (interior, edges) = shape.trimmed_regions([0.0, 0.0, 1.0, 1.0]).unwrap();
        assert!(near(interior, [0.0, 0.1375, 0.78, 0.725]), "{interior:?}");
        assert_eq!(edges[2][2], 0.0);
        assert!(
            near(edges[3], [0.78, 0.1375, 0.22, 0.725]),
            "{:?}",
            edges[3]
        );
    }

    #[test]
    fn border_regions_preserve_edges_without_overlapping_alpha() {
        let shape = Shape::new(
            Bounds {
                origin: point(ScaledPixels(0.0), ScaledPixels(0.0)),
                size: size(ScaledPixels(100.0), ScaledPixels(80.0)),
            },
            [12.0, 8.0, 16.0, 4.0],
            [12.0, 8.0, 16.0, 4.0],
            Edges {
                top: ScaledPixels(2.0),
                right: ScaledPixels(3.0),
                bottom: ScaledPixels(4.0),
                left: ScaledPixels(5.0),
            },
            transparent_black(),
            BorderStyle::Solid,
            [0.0, 0.0, 1.0, 1.0],
        );
        let regions = shape.border_regions().unwrap();
        for y in 0..80 {
            for x in 0..100 {
                let p = [(x as f32 + 0.5) / 100.0, (y as f32 + 0.5) / 80.0];
                let covered = regions
                    .iter()
                    .filter(|r| {
                        p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
                    })
                    .count();
                assert!(covered <= 1, "overlapping strips at {x},{y}");
                if x < 13 || x >= 83 || y < 13 || y >= 63 {
                    assert_eq!(covered, 1);
                }
                if (20..80).contains(&x) && (20..60).contains(&y) {
                    assert_eq!(covered, 0);
                }
            }
        }
        let mut thick = shape;
        thick.widths = [60.0; 4];
        assert!(thick.border_regions().is_none());
    }

    #[test]
    fn normalizes_overlapping_radii_and_maps_atlas_uv_to_local_pixels() {
        let shape = Shape::new(
            Bounds {
                origin: point(ScaledPixels(0.0), ScaledPixels(0.0)),
                size: size(ScaledPixels(100.0), ScaledPixels(40.0)),
            },
            [80.0; 4],
            [80.0; 4],
            Edges::default(),
            transparent_black(),
            BorderStyle::Solid,
            [0.25, 0.5, 0.125, 0.25],
        );
        assert_eq!(shape.radii_x, [20.0; 4]);
        assert_eq!(shape.radii_y, [20.0; 4]);
        assert_eq!(shape.mapping, [800.0, 160.0, -200.0, -80.0]);
        assert_eq!(shape.mapping[0] * 0.375 + shape.mapping[2], 100.0);
        assert_eq!(std::mem::size_of::<Shape>(), 96);
    }
}
