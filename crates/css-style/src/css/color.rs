//! Colours: names, hex, and every CSS colour function a page is likely to use.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for Color {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
    pub const TRANSPARENT: Color = Color {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);
}

pub fn parse_color(s: &str) -> Option<Color> {
    let s = s.trim();
    if let Some(hex) = s.strip_prefix('#') {
        return parse_hex(hex);
    }
    if let Some((name, args)) = s.strip_suffix(')').and_then(|s| s.split_once('(')) {
        return parse_function(&name.trim().to_ascii_lowercase(), args);
    }
    if s.len() > 24 || !s.is_ascii() {
        return None;
    }
    named(&s.to_ascii_lowercase())
}

fn parse_hex(hex: &str) -> Option<Color> {
    let digits: Vec<u8> = hex
        .chars()
        .map(|c| c.to_digit(16).map(|d| d as u8))
        .collect::<Option<_>>()?;
    let short = |i: usize| digits.get(i).map_or(255, |d| d * 17);
    let long = |i: usize| {
        digits
            .get(i * 2)
            .map_or(255, |d| d * 16 + digits[i * 2 + 1])
    };
    match digits.len() {
        3 | 4 => Some(Color::rgba(short(0), short(1), short(2), short(3))),
        6 | 8 => Some(Color::rgba(long(0), long(1), long(2), long(3))),
        _ => None,
    }
}

fn parse_function(name: &str, args: &str) -> Option<Color> {
    match name {
        "color-mix" => return color_mix(args),
        // Pages are always shown in the light scheme.
        "light-dark" => return parse_color(super::split_commas(args).first()?),
        _ => {}
    }
    let parts: Vec<&str> = args
        .split([',', '/', ' ', '\t', '\n'])
        .filter(|p| !p.is_empty())
        .collect();
    let parts = if name == "color" {
        parts.get(1..)? // The colour space: all are close to sRGB.
    } else {
        &parts[..]
    };
    let [x, y, z] = [parts.first()?, parts.get(1)?, parts.get(2)?];
    let alpha = parts.get(3).map_or(Some(1.0), |p| number(p, 1.0))?;
    let byte = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    let (r, g, b) = match name {
        "rgb" | "rgba" => (number(x, 255.0)?, number(y, 255.0)?, number(z, 255.0)?),
        "hsl" | "hsla" => {
            let (r, g, b) = hsl_to_rgb(
                hue(x)?,
                (number(y, 100.0)? / 100.0).clamp(0.0, 1.0),
                (number(z, 100.0)? / 100.0).clamp(0.0, 1.0),
            );
            (f32::from(r), f32::from(g), f32::from(b))
        }
        "hwb" => {
            let (white, black) = (number(y, 100.0)? / 100.0, number(z, 100.0)? / 100.0);
            let (r, g, b) = hsl_to_rgb(hue(x)?, 1.0, 0.5);
            let mix = |c: u8| f32::from(c) * (1.0 - white - black).max(0.0) + white * 255.0;
            (mix(r), mix(g), mix(b))
        }
        "oklab" => oklab(number(x, 1.0)?, number(y, 0.4)?, number(z, 0.4)?),
        "oklch" => {
            let (c, h) = (number(y, 0.4)?, hue(z)?.to_radians());
            oklab(number(x, 1.0)?, c * h.cos(), c * h.sin())
        }
        "lab" => lab(number(x, 100.0)?, number(y, 125.0)?, number(z, 125.0)?),
        "lch" => {
            let (c, h) = (number(y, 150.0)?, hue(z)?.to_radians());
            lab(number(x, 100.0)?, c * h.cos(), c * h.sin())
        }
        "color" => (
            number(x, 1.0)? * 255.0,
            number(y, 1.0)? * 255.0,
            number(z, 1.0)? * 255.0,
        ),
        _ => return None,
    };
    let alpha = byte(alpha * 255.0);
    Some(Color::rgba(byte(r), byte(g), byte(b), alpha))
}

/// A number, or a percentage of `whole`. `none` is zero.
fn number(s: &str, whole: f32) -> Option<f32> {
    let v = match s.strip_suffix('%') {
        Some(p) => p.parse::<f32>().ok()? * whole / 100.0,
        None if s == "none" => 0.0,
        None => s.parse::<f32>().ok()?,
    };
    v.is_finite().then_some(v)
}

/// In degrees, from 0 to 360.
fn hue(s: &str) -> Option<f32> {
    let v = if let Some(v) = s.strip_suffix("turn") {
        number(v, 0.0)? * 360.0
    } else if let Some(v) = s.strip_suffix("rad") {
        number(v, 0.0)?.to_degrees()
    } else {
        number(s.trim_end_matches("deg"), 360.0)?
    };
    Some(v.rem_euclid(360.0))
}

fn gamma(v: f32) -> f32 {
    255.0
        * if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
}

fn oklab(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    (
        gamma(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_),
        gamma(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_),
        gamma(-0.004_196_086 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
    )
}

/// CIE Lab with a D50 white.
fn lab(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let fy = (l + 16.0) / 116.0;
    let f = |t: f32| {
        if t > 6.0 / 29.0 {
            t.powi(3)
        } else {
            (116.0 * t - 16.0) / 903.3
        }
    };
    let (x, y, z) = (
        0.964_22 * f(fy + a / 500.0),
        f(fy),
        0.825_21 * f(fy - b / 200.0),
    );
    (
        gamma(3.133_856 * x - 1.616_867 * y - 0.490_615 * z),
        gamma(-0.978_768 * x + 1.916_142 * y + 0.033_454 * z),
        gamma(0.071_945 * x - 0.228_991 * y + 1.405_243 * z),
    )
}

/// `color-mix(in <space>, a 30%, b)`, always mixed in sRGB.
fn color_mix(args: &str) -> Option<Color> {
    let parts = super::split_commas(args);
    let side = |s: &str| -> Option<(Color, Option<f32>)> {
        match s.rsplit_once(char::is_whitespace) {
            Some((c, p)) if p.ends_with('%') => {
                Some((parse_color(c)?, Some(number(p, 1.0)?.clamp(0.0, 1.0))))
            }
            _ => Some((parse_color(s)?, None)),
        }
    };
    let ((a, pa), (b, pb)) = (side(parts.get(1)?)?, side(parts.get(2)?)?);
    let (wa, wb) = match (pa, pb) {
        (Some(a), Some(b)) => (a, b),
        (Some(a), None) => (a, 1.0 - a),
        (None, Some(b)) => (1.0 - b, b),
        (None, None) => (0.5, 0.5),
    };
    let sum = wa + wb;
    if sum <= 0.0 {
        return None;
    }
    let (wa, wb) = (wa / sum, wb / sum);
    let (aa, ab) = (f32::from(a.a) * wa, f32::from(b.a) * wb);
    let alpha = aa + ab;
    let mix = |x: u8, y: u8| {
        if alpha > 0.0 {
            ((f32::from(x) * aa + f32::from(y) * ab) / alpha).round() as u8
        } else {
            0
        }
    };
    let faded = (alpha * sum.min(1.0)).round() as u8;
    Some(Color::rgba(
        mix(a.r, b.r),
        mix(a.g, b.g),
        mix(a.b, b.b),
        faded,
    ))
}

fn named(name: &str) -> Option<Color> {
    Some(match name {
        "black" => Color::rgb(0, 0, 0),
        "white" => Color::rgb(255, 255, 255),
        "red" => Color::rgb(255, 0, 0),
        "green" => Color::rgb(0, 128, 0),
        "lime" => Color::rgb(0, 255, 0),
        "blue" => Color::rgb(0, 0, 255),
        "yellow" => Color::rgb(255, 255, 0),
        "cyan" | "aqua" => Color::rgb(0, 255, 255),
        "magenta" | "fuchsia" => Color::rgb(255, 0, 255),
        "gray" | "grey" => Color::rgb(128, 128, 128),
        "silver" => Color::rgb(192, 192, 192),
        "maroon" => Color::rgb(128, 0, 0),
        "olive" => Color::rgb(128, 128, 0),
        "navy" => Color::rgb(0, 0, 128),
        "teal" => Color::rgb(0, 128, 128),
        "purple" => Color::rgb(128, 0, 128),
        "orange" => Color::rgb(255, 165, 0),
        "pink" => Color::rgb(255, 192, 203),
        "brown" => Color::rgb(165, 42, 42),
        "transparent" => Color::TRANSPARENT,
        "aliceblue" => Color::rgb(240, 248, 255),
        "antiquewhite" => Color::rgb(250, 235, 215),
        "aquamarine" => Color::rgb(127, 255, 212),
        "azure" => Color::rgb(240, 255, 255),
        "beige" => Color::rgb(245, 245, 220),
        "bisque" => Color::rgb(255, 228, 196),
        "blanchedalmond" => Color::rgb(255, 235, 205),
        "blueviolet" => Color::rgb(138, 43, 226),
        "burlywood" => Color::rgb(222, 184, 135),
        "cadetblue" => Color::rgb(95, 158, 160),
        "chartreuse" => Color::rgb(127, 255, 0),
        "chocolate" => Color::rgb(210, 105, 30),
        "coral" => Color::rgb(255, 127, 80),
        "cornflowerblue" => Color::rgb(100, 149, 237),
        "cornsilk" => Color::rgb(255, 248, 220),
        "crimson" => Color::rgb(220, 20, 60),
        "darkblue" => Color::rgb(0, 0, 139),
        "darkcyan" => Color::rgb(0, 139, 139),
        "darkgoldenrod" => Color::rgb(184, 134, 11),
        "darkgray" | "darkgrey" => Color::rgb(169, 169, 169),
        "darkgreen" => Color::rgb(0, 100, 0),
        "darkkhaki" => Color::rgb(189, 183, 107),
        "darkmagenta" => Color::rgb(139, 0, 139),
        "darkolivegreen" => Color::rgb(85, 107, 47),
        "darkorange" => Color::rgb(255, 140, 0),
        "darkorchid" => Color::rgb(153, 50, 204),
        "darkred" => Color::rgb(139, 0, 0),
        "darksalmon" => Color::rgb(233, 150, 122),
        "darkseagreen" => Color::rgb(143, 188, 143),
        "darkslateblue" => Color::rgb(72, 61, 139),
        "darkslategray" | "darkslategrey" => Color::rgb(47, 79, 79),
        "darkturquoise" => Color::rgb(0, 206, 209),
        "darkviolet" => Color::rgb(148, 0, 211),
        "deeppink" => Color::rgb(255, 20, 147),
        "deepskyblue" => Color::rgb(0, 191, 255),
        "dimgray" | "dimgrey" => Color::rgb(105, 105, 105),
        "dodgerblue" => Color::rgb(30, 144, 255),
        "firebrick" => Color::rgb(178, 34, 34),
        "floralwhite" => Color::rgb(255, 250, 240),
        "forestgreen" => Color::rgb(34, 139, 34),
        "gainsboro" => Color::rgb(220, 220, 220),
        "ghostwhite" => Color::rgb(248, 248, 255),
        "gold" => Color::rgb(255, 215, 0),
        "goldenrod" => Color::rgb(218, 165, 32),
        "greenyellow" => Color::rgb(173, 255, 47),
        "honeydew" => Color::rgb(240, 255, 240),
        "hotpink" => Color::rgb(255, 105, 180),
        "indianred" => Color::rgb(205, 92, 92),
        "indigo" => Color::rgb(75, 0, 130),
        "ivory" => Color::rgb(255, 255, 240),
        "khaki" => Color::rgb(240, 230, 140),
        "lavender" => Color::rgb(230, 230, 250),
        "lavenderblush" => Color::rgb(255, 240, 245),
        "lawngreen" => Color::rgb(124, 252, 0),
        "lemonchiffon" => Color::rgb(255, 250, 205),
        "lightblue" => Color::rgb(173, 216, 230),
        "lightcoral" => Color::rgb(240, 128, 128),
        "lightcyan" => Color::rgb(224, 255, 255),
        "lightgoldenrodyellow" => Color::rgb(250, 250, 210),
        "lightgray" | "lightgrey" => Color::rgb(211, 211, 211),
        "lightgreen" => Color::rgb(144, 238, 144),
        "lightpink" => Color::rgb(255, 182, 193),
        "lightsalmon" => Color::rgb(255, 160, 122),
        "lightseagreen" => Color::rgb(32, 178, 170),
        "lightskyblue" => Color::rgb(135, 206, 250),
        "lightslategray" | "lightslategrey" => Color::rgb(119, 136, 153),
        "lightsteelblue" => Color::rgb(176, 196, 222),
        "lightyellow" => Color::rgb(255, 255, 224),
        "limegreen" => Color::rgb(50, 205, 50),
        "linen" => Color::rgb(250, 240, 230),
        "mediumaquamarine" => Color::rgb(102, 205, 170),
        "mediumblue" => Color::rgb(0, 0, 205),
        "mediumorchid" => Color::rgb(186, 85, 211),
        "mediumpurple" => Color::rgb(147, 112, 219),
        "mediumseagreen" => Color::rgb(60, 179, 113),
        "mediumslateblue" => Color::rgb(123, 104, 238),
        "mediumspringgreen" => Color::rgb(0, 250, 154),
        "mediumturquoise" => Color::rgb(72, 209, 204),
        "mediumvioletred" => Color::rgb(199, 21, 133),
        "midnightblue" => Color::rgb(25, 25, 112),
        "mintcream" => Color::rgb(245, 255, 250),
        "mistyrose" => Color::rgb(255, 228, 225),
        "moccasin" => Color::rgb(255, 228, 181),
        "navajowhite" => Color::rgb(255, 222, 173),
        "oldlace" => Color::rgb(253, 245, 230),
        "olivedrab" => Color::rgb(107, 142, 35),
        "orangered" => Color::rgb(255, 69, 0),
        "orchid" => Color::rgb(218, 112, 214),
        "palegoldenrod" => Color::rgb(238, 232, 170),
        "palegreen" => Color::rgb(152, 251, 152),
        "paleturquoise" => Color::rgb(175, 238, 238),
        "palevioletred" => Color::rgb(219, 112, 147),
        "papayawhip" => Color::rgb(255, 239, 213),
        "peachpuff" => Color::rgb(255, 218, 185),
        "peru" => Color::rgb(205, 133, 63),
        "plum" => Color::rgb(221, 160, 221),
        "powderblue" => Color::rgb(176, 224, 230),
        "rebeccapurple" => Color::rgb(102, 51, 153),
        "rosybrown" => Color::rgb(188, 143, 143),
        "royalblue" => Color::rgb(65, 105, 225),
        "saddlebrown" => Color::rgb(139, 69, 19),
        "salmon" => Color::rgb(250, 128, 114),
        "sandybrown" => Color::rgb(244, 164, 96),
        "seagreen" => Color::rgb(46, 139, 87),
        "seashell" => Color::rgb(255, 245, 238),
        "sienna" => Color::rgb(160, 82, 45),
        "skyblue" => Color::rgb(135, 206, 235),
        "slateblue" => Color::rgb(106, 90, 205),
        "slategray" | "slategrey" => Color::rgb(112, 128, 144),
        "snow" => Color::rgb(255, 250, 250),
        "springgreen" => Color::rgb(0, 255, 127),
        "steelblue" => Color::rgb(70, 130, 180),
        "tan" => Color::rgb(210, 180, 140),
        "thistle" => Color::rgb(216, 191, 216),
        "tomato" => Color::rgb(255, 99, 71),
        "turquoise" => Color::rgb(64, 224, 208),
        "violet" => Color::rgb(238, 130, 238),
        "wheat" => Color::rgb(245, 222, 179),
        "whitesmoke" => Color::rgb(245, 245, 245),
        "yellowgreen" => Color::rgb(154, 205, 50),
        _ => return None,
    })
}

/// Convert HSL (hue 0-360, saturation 0-1, lightness 0-1) to RGB.
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let h_prime = h / 60.0;
    let x = c * (1.0 - (h_prime % 2.0 - 1.0).abs());
    let (r1, g1, b1) = if h_prime < 1.0 {
        (c, x, 0.0)
    } else if h_prime < 2.0 {
        (x, c, 0.0)
    } else if h_prime < 3.0 {
        (0.0, c, x)
    } else if h_prime < 4.0 {
        (0.0, x, c)
    } else if h_prime < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - c / 2.0;
    let r = ((r1 + m) * 255.0).clamp(0.0, 255.0) as u8;
    let g = ((g1 + m) * 255.0).clamp(0.0, 255.0) as u8;
    let b = ((b1 + m) * 255.0).clamp(0.0, 255.0) as u8;
    (r, g, b)
}
