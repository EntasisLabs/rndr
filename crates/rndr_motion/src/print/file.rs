//! Files that the program of a printer opens.

use std::fmt::Write;

use super::*;

/// A solid as a printer has it: in millimetres, with Z up.
pub(super) struct Body {
    /// Which of the colours it has.
    pub color: usize,
    pub places: Vec<DVec3>,
    pub corners: Vec<[usize; 3]>,
}

/// What a printer gets. See [`Workshop::print`].
pub struct Printout {
    /// Things that aren't connected, each as what of it has one colour.
    pub(super) things: Vec<Vec<Body>>,
    colors: Vec<Color>,
    /// Everything as one, whatever its colour.
    pub(super) all: Body,
    size: DVec3,
    volume: f64,
}

impl std::fmt::Debug for Printout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Printout")
            .field("things", &self.things.len())
            .field("colors", &self.colors.len())
            .field("size", &self.size)
            .finish()
    }
}

impl Body {
    fn new(solid: &Manifold, color: usize) -> Self {
        let mesh = solid.get_mesh_gl64(-1);
        // The front of the scene is the front of the bed.
        let turned = |at: DVec3| DVec3::new(at.x, -at.z, at.y);
        let corners = (0..mesh.num_tri()).map(|at| mesh.get_tri_verts(at).map(|v| v as usize));
        Self {
            color,
            places: places(&mesh).into_iter().map(turned).collect(),
            corners: corners.collect(),
        }
    }
}

impl Printout {
    pub(super) fn new(lumps: &[Vec<(Color, Manifold)>]) -> Self {
        let mut colors: Vec<Color> = Vec::new();
        let mut number = |color: Color| {
            let known = colors.iter().position(|own| *own == color);
            known.unwrap_or_else(|| {
                colors.push(color);
                colors.len() - 1
            })
        };
        let things = lumps.iter().map(|lump| {
            let bodies = lump
                .iter()
                .map(|(color, own)| Body::new(own, number(*color)));
            bodies.collect()
        });
        let things = things.collect();
        let all = add_up(lumps.iter().flatten().map(|(_, own)| own));
        let [low, high] = bounds(&all);
        Self {
            things,
            colors,
            size: high - low,
            volume: all.volume(),
            all: Body::new(&all, 0),
        }
    }

    /// How wide, how high and how deep all of it is, in millimetres.
    pub fn size(&self) -> [f32; 3] {
        self.size.as_vec3().to_array()
    }

    /// How much there is of it, in cubic centimetres. It weighs less when it isn't
    /// filled.
    pub fn volume(&self) -> f32 {
        (self.volume / 1000.0) as f32
    }

    /// How many colours it has.
    pub fn colors(&self) -> usize {
        self.colors.len()
    }

    /// As a 3MF file, which has the size and the colours too. What isn't connected can be
    /// moved by itself.
    pub fn to_3mf(&self) -> Vec<u8> {
        let mut model = String::from(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
             <model unit=\"millimeter\" xml:lang=\"en-US\" \
             xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">\n\
             <metadata name=\"Application\">rndr motion</metadata>\n<resources>\n\
             <basematerials id=\"1\">\n",
        );
        for (at, color) in self.colors.iter().enumerate() {
            let [r, g, b] = [color.r, color.g, color.b].map(|v| (v * 255.0).round() as u8);
            line(
                &mut model,
                format_args!(
                    "<base name=\"Colour {}\" displaycolor=\"#{r:02X}{g:02X}{b:02X}FF\"/>",
                    at + 1
                ),
            );
        }
        model.push_str("</basematerials>\n");
        let mut id = 1;
        let mut items = Vec::new();
        for bodies in &self.things {
            let first = id + 1;
            for body in bodies {
                id += 1;
                body.write(&mut model, id);
            }
            // One of several colours is made of those.
            if bodies.len() > 1 {
                let parts = first..=id;
                id += 1;
                line(
                    &mut model,
                    format_args!("<object id=\"{id}\" type=\"model\"><components>"),
                );
                for part in parts {
                    line(&mut model, format_args!("<component objectid=\"{part}\"/>"));
                }
                model.push_str("</components></object>\n");
            }
            items.push(id);
        }
        model.push_str("</resources>\n<build>\n");
        for id in items {
            line(&mut model, format_args!("<item objectid=\"{id}\"/>"));
        }
        model.push_str("</build>\n</model>\n");
        zip(&[
            (
                "[Content_Types].xml",
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
                 <Default Extension=\"rels\" \
                 ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
                 <Default Extension=\"model\" \
                 ContentType=\"application/vnd.ms-package.3dmanufacturing-3dmodel+xml\"/>\
                 </Types>",
            ),
            (
                "_rels/.rels",
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
                 <Relationships \
                 xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
                 <Relationship Target=\"/3D/3dmodel.model\" Id=\"rel0\" \
                 Type=\"http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel\"/>\
                 </Relationships>",
            ),
            ("3D/3dmodel.model", &model),
        ])
    }

    /// As an STL file, which every program reads, but which only has the shape.
    pub fn to_stl(&self) -> Vec<u8> {
        let mut file = vec![0; 80];
        let title = b"Made with rndr motion, in millimetres";
        file[..title.len()].copy_from_slice(title);
        file.extend((self.all.corners.len() as u32).to_le_bytes());
        for corners in &self.all.corners {
            let [a, b, c] = corners.map(|v| self.all.places[v]);
            let normal = (b - a).cross(c - a).normalize_or_zero();
            for at in [normal, a, b, c] {
                let floats = at.as_vec3().to_array();
                file.extend(floats.into_iter().flat_map(f32::to_le_bytes));
            }
            file.extend([0; 2]);
        }
        file
    }
}

impl Body {
    fn write(&self, model: &mut String, id: usize) {
        line(
            model,
            format_args!(
                "<object id=\"{id}\" type=\"model\" pid=\"1\" pindex=\"{}\"><mesh><vertices>",
                self.color
            ),
        );
        for at in &self.places {
            line(
                model,
                format_args!(
                    "<vertex x=\"{:.5}\" y=\"{:.5}\" z=\"{:.5}\"/>",
                    at.x, at.y, at.z
                ),
            );
        }
        model.push_str("</vertices><triangles>\n");
        for [a, b, c] in &self.corners {
            line(
                model,
                format_args!("<triangle v1=\"{a}\" v2=\"{b}\" v3=\"{c}\"/>"),
            );
        }
        model.push_str("</triangles></mesh></object>\n");
    }
}

fn line(text: &mut String, what: std::fmt::Arguments<'_>) {
    writeln!(text, "{what}").expect("writing to a string can't fail");
}

/// A zip file of `files`, each with its name.
fn zip(files: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = Vec::new();
    let mut list = Vec::new();
    for (name, text) in files {
        let packed = miniz_oxide::deflate::compress_to_vec(text.as_bytes(), 6);
        let mut about = Vec::new();
        // Version 2.0, no flags, deflate, and midnight on the first day it can say.
        for number in [20u16, 0, 8, 0, 0x21] {
            about.extend(number.to_le_bytes());
        }
        for number in [crc(text.as_bytes()), packed.len() as u32, text.len() as u32] {
            about.extend(number.to_le_bytes());
        }
        about.extend((name.len() as u16).to_le_bytes());
        about.extend([0; 2]);
        let at = zip.len() as u32;
        zip.extend(b"PK\x03\x04");
        zip.extend(&about);
        zip.extend(name.as_bytes());
        zip.extend(packed);
        list.extend(b"PK\x01\x02\x14\x00");
        list.extend(&about);
        list.extend([0; 10]);
        list.extend(at.to_le_bytes());
        list.extend(name.as_bytes());
    }
    let at = zip.len() as u32;
    let count = (files.len() as u16).to_le_bytes();
    zip.extend(&list);
    zip.extend(b"PK\x05\x06\0\0\0\0");
    zip.extend([count, count].concat());
    zip.extend((list.len() as u32).to_le_bytes());
    zip.extend(at.to_le_bytes());
    zip.extend([0; 2]);
    zip
}

/// The checksum that a zip file has of each of its files.
fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |crc, byte| {
        (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
            (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg())
        })
    })
}
