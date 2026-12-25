use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::OnceLock;

use meta_mol::Element;
use serde::Deserialize;

use crate::spherical::odd_factorial;
use crate::{AngularKind, BasisError};

/// Angular momentum, exponents and normalized coefficients.
type RawShell = (u8, Vec<f64>, Vec<f64>);

/// One embedded basis set, parsed on first use.
pub(crate) struct Entry {
    pub name: &'static str,
    pub kind: AngularKind,
    json: &'static [u8],
    elements: OnceLock<HashMap<u8, Vec<RawShell>>>,
}

macro_rules! library {
    ($($name:literal, $kind:ident, $file:literal;)*) => {
        const NAMES: &[&str] = &[$($name),*];
        static LIBRARY: [Entry; NAMES.len()] = [$(Entry {
            name: $name,
            kind: AngularKind::$kind,
            json: include_bytes!(concat!("../data/", $file)),
            elements: OnceLock::new(),
        }),*];
    };
}

library! {
    "STO-3G", Spherical, "sto-3g.json";
    "3-21G", Cartesian, "3-21g.json";
    "6-31G", Cartesian, "6-31g.json";
    "6-31G*", Cartesian, "6-31gs.json";
    "6-31G**", Cartesian, "6-31gss.json";
    "6-31+G*", Cartesian, "6-31pgs.json";
    "6-31++G**", Cartesian, "6-31ppgss.json";
    "6-311G", Spherical, "6-311g.json";
    "6-311G*", Spherical, "6-311gs.json";
    "6-311G**", Spherical, "6-311gss.json";
    "6-311++G**", Spherical, "6-311ppgss.json";
    "cc-pVDZ", Spherical, "cc-pvdz.json";
    "cc-pVTZ", Spherical, "cc-pvtz.json";
    "def2-SVP", Spherical, "def2-svp.json";
    "def2-TZVP", Spherical, "def2-tzvp.json";
    "def2-universal-jfit", Spherical, "def2-universal-jfit.json";
}

/// Names of the built-in basis sets.
pub fn available() -> &'static [&'static str] {
    NAMES
}

/// Finds a set, ignoring case and spaces, with (d) and (d,p) read as * and **.
pub(crate) fn find(name: &str) -> Result<&'static Entry, BasisError> {
    let wanted = name
        .to_lowercase()
        .replace(' ', "")
        .replace("(d,p)", "**")
        .replace("(d)", "*");
    LIBRARY
        .iter()
        .find(|entry| entry.name.to_lowercase() == wanted)
        .ok_or_else(|| BasisError::UnknownBasis {
            name: name.to_string(),
            available: NAMES,
        })
}

impl Entry {
    pub fn element(&'static self, element: Element) -> Result<&'static [RawShell], BasisError> {
        self.elements
            .get_or_init(|| parse(self.json))
            .get(&element.z())
            .map(Vec::as_slice)
            .ok_or(BasisError::MissingElement {
                basis: self.name,
                symbol: element.symbol(),
            })
    }
}

/// The parts of the Basis Set Exchange format that are used here.
#[derive(Deserialize)]
struct SetData {
    elements: HashMap<u8, ElementData>,
}

#[derive(Deserialize)]
struct ElementData {
    electron_shells: Vec<ShellData>,
}

#[derive(Deserialize)]
struct ShellData {
    angular_momentum: Vec<u8>,
    exponents: Vec<String>,
    coefficients: Vec<Vec<String>>,
}

/// Reads embedded data. The tests read every set, so a failure here is a build error.
fn parse(json: &[u8]) -> HashMap<u8, Vec<RawShell>> {
    let data: SetData = serde_json::from_slice(json).expect("embedded basis set is valid JSON");
    data.elements
        .into_iter()
        .map(|(z, element)| (z, element.electron_shells.iter().flat_map(split).collect()))
        .collect()
}

/// Makes one shell of each coefficient column. In an sp shell each column has its own
/// angular momentum; in a general contraction they share one.
fn split(shell: &ShellData) -> Vec<RawShell> {
    let number = |text: &String| -> f64 { text.parse().expect("embedded number is valid") };
    let exps: Vec<f64> = shell.exponents.iter().map(number).collect();
    let columns = shell.coefficients.iter().enumerate();
    columns
        .map(|(k, column)| {
            let l = match shell.angular_momentum[..] {
                [l] => l,
                ref several => several[k],
            };
            let (exps, coefs) = exps
                .iter()
                .zip(column.iter().map(number))
                .filter(|(_, coef)| *coef != 0.0)
                .unzip();
            normalized(l, exps, coefs)
        })
        .collect()
}

/// Turns coefficients of normalized primitives into coefficients of plain Gaussians,
/// scaled so that the contracted xˡ function has self-overlap 1.
fn normalized(l: u8, exps: Vec<f64>, mut coefs: Vec<f64>) -> RawShell {
    let l_real = f64::from(l);
    let mut square = 0.0;
    for (a, ca) in exps.iter().zip(&coefs) {
        for (b, cb) in exps.iter().zip(&coefs) {
            square += ca * cb * (2.0 * (a * b).sqrt() / (a + b)).powf(l_real + 1.5);
        }
    }
    let angular = odd_factorial(i32::from(l)).sqrt() * square.sqrt();
    for (a, coef) in exps.iter().zip(&mut coefs) {
        *coef *= (2.0 * a / PI).powf(0.75) * (4.0 * a).powf(l_real / 2.0) / angular;
    }
    (l, exps, coefs)
}
