//! Crystallographic analysis: PXRD, RDF, lattice planes, metrics, SAED,
//! polyhedral distortion and structure transformations.
//!
//! Direct port of crystal++ 1.7.0 `CrystalAnalysis.cpp`:
//!   * powder X-ray diffraction with Cromer-Mann form factors, Lorentz-
//!     polarization correction, systematic-absence filtering and pseudo-Voigt
//!     profile synthesis;
//!   * radial distribution function g(r);
//!   * Miller planes, d-spacings, interplanar angles and supercell clipping;
//!   * crystal system classification, density, packing fraction, dihedral;
//!   * reciprocal-cell metrics and SAED simulation (Mott-Bethe electron
//!     scattering factors);
//!   * coordination polyhedra: Baur distortion index, Hoppe ECoN, convex hull
//!     volume, shape classification;
//!   * Wyckoff-style site multiplicities and structure transformations.
//!
//! Performance and security notes (round 2):
//!   * the PXRD structure-factor inner loop advances atom phases by rotation
//!     along each `l` row (one `sin_cos` per atom and `k` row instead of per
//!     reflection) and only evaluates `l` values that can lie in the Ewald
//!     sphere;
//!   * the cost of every PXRD `h` slice is pre-checked against the remaining
//!     scatterer work budget before the slice starts (audit R-4);
//!   * the RDF pair scan enumerates lattice images inline without per-pair
//!     allocation or sorting and has its own shift-work budget;
//!   * `export_xrd_csv` writes a same-directory temp file (`create_new`),
//!     syncs it and renames it over the destination (audit R-2).

use crate::bonding::{rebuild_bond_table, BondingOptions};
use crate::cell::Cell;
use crate::elements::{element_symbol, get_element};
use crate::math::{clamp_f64, Color, DVec3, IVec3, Vec3, DEG_TO_RAD, PI, RAD_TO_DEG};
use crate::structure::{
    bond_flags, refresh_structure, Atom, AtomSite, Structure, MAX_EXPANDED_ATOMS,
};
use crate::symmetry::SymOp;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

// ------------------------------------------------------------------ Powder XRD
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XrdRadiation {
    CuKa,
    MoKa,
    CoKa,
    CrKa,
    Synchrotron,
}

#[derive(Clone, Debug)]
pub struct XrdParams {
    pub wavelength: f64,
    pub two_theta_min: f64,
    pub two_theta_max: f64,
    pub profile_step: f64,
    pub fwhm: f64,
    pub eta: f64,
    pub default_biso: f64,
    pub min_relative_intensity: f64,
    pub max_reflections: usize,
}

impl Default for XrdParams {
    fn default() -> Self {
        Self {
            wavelength: 1.540598,
            two_theta_min: 5.0,
            two_theta_max: 90.0,
            profile_step: 0.10,
            fwhm: 0.22,
            eta: 0.45,
            default_biso: 0.50,
            min_relative_intensity: 0.15,
            max_reflections: 200_000,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct XrdPeak {
    pub h: i32,
    pub k: i32,
    pub l: i32,
    pub multiplicity: i32,
    pub two_theta: f64,
    pub d_spacing: f64,
    pub intensity: f64,
    pub raw_intensity: f64,
    pub structure_factor: f64,
}

#[derive(Clone, Debug, Default)]
pub struct XrdPattern {
    pub wavelength: f64,
    pub two_theta_min: f64,
    pub two_theta_max: f64,
    pub profile_step: f64,
    pub peaks: Vec<XrdPeak>,
    pub profile: Vec<f32>,
    pub reflections_tested: usize,
    pub truncated: bool,
}

pub fn xrd_wavelength(radiation: XrdRadiation) -> f64 {
    match radiation {
        XrdRadiation::CuKa => 1.540598,
        XrdRadiation::MoKa => 0.710730,
        XrdRadiation::CoKa => 1.788970,
        XrdRadiation::CrKa => 2.289700,
        XrdRadiation::Synchrotron => 0.413280,
    }
}

pub fn xrd_radiation_name(radiation: XrdRadiation) -> &'static str {
    match radiation {
        XrdRadiation::CuKa => "Cu Kα",
        XrdRadiation::MoKa => "Mo Kα",
        XrdRadiation::CoKa => "Co Kα",
        XrdRadiation::CrKa => "Cr Kα",
        XrdRadiation::Synchrotron => "Synchrotron",
    }
}

pub fn xrd_radiation_from_index(index: usize) -> XrdRadiation {
    match index {
        1 => XrdRadiation::MoKa,
        2 => XrdRadiation::CoKa,
        3 => XrdRadiation::CrKa,
        4 => XrdRadiation::Synchrotron,
        _ => XrdRadiation::CuKa,
    }
}

// Cromer-Mann coefficients (International Tables Vol. C, Table 6.1.1.4) for
// neutral atoms Z = 1..98.
struct CromerMann {
    a: [f64; 4],
    b: [f64; 4],
    c: f64,
}

const CM_ZERO: CromerMann = CromerMann {
    a: [0.0; 4],
    b: [0.0; 4],
    c: 0.0,
};

const CROMER_MANN: [CromerMann; 99] = [
    CM_ZERO, // 0: placeholder
    CromerMann {
        a: [0.493002, 0.322912, 0.140191, 0.040810],
        b: [10.5109, 26.1257, 3.14236, 57.7997],
        c: 0.003038,
    }, // 1 H
    CromerMann {
        a: [0.8734, 0.6309, 0.3112, 0.1780],
        b: [9.1037, 3.3568, 22.9276, 0.9821],
        c: 0.0064,
    }, // 2 He
    CromerMann {
        a: [1.1282, 0.7508, 0.6175, 0.4653],
        b: [3.9546, 1.0524, 85.3905, 168.261],
        c: 0.0377,
    }, // 3 Li
    CromerMann {
        a: [1.5919, 1.1278, 0.5391, 0.7029],
        b: [43.6427, 1.8623, 103.483, 0.5420],
        c: 0.0385,
    }, // 4 Be
    CromerMann {
        a: [2.0545, 1.3326, 1.0979, 0.7068],
        b: [23.2185, 1.0210, 60.3498, 0.1403],
        c: -0.1932,
    }, // 5 B
    CromerMann {
        a: [2.3100, 1.0200, 1.5886, 0.8650],
        b: [20.8439, 10.2075, 0.5687, 51.6512],
        c: 0.2156,
    }, // 6 C
    CromerMann {
        a: [12.2126, 3.1322, 2.0125, 1.1663],
        b: [0.00570, 9.8933, 28.9975, 0.5826],
        c: -11.529,
    }, // 7 N
    CromerMann {
        a: [3.0485, 2.2868, 1.5463, 0.8670],
        b: [13.2771, 5.7011, 0.3239, 32.9089],
        c: 0.2508,
    }, // 8 O
    CromerMann {
        a: [3.5392, 2.6412, 1.5170, 1.0243],
        b: [10.2825, 4.2944, 0.2615, 26.1476],
        c: 0.2776,
    }, // 9 F
    CromerMann {
        a: [3.9553, 3.1125, 1.4546, 1.1251],
        b: [8.4042, 3.4262, 0.2306, 21.7184],
        c: 0.3515,
    }, // 10 Ne
    CromerMann {
        a: [4.7626, 3.1736, 1.2674, 1.1128],
        b: [3.2850, 8.8422, 0.3136, 129.424],
        c: 0.6760,
    }, // 11 Na
    CromerMann {
        a: [5.4204, 2.1735, 1.2269, 2.3073],
        b: [2.8275, 79.2611, 0.3808, 7.1937],
        c: 0.8584,
    }, // 12 Mg
    CromerMann {
        a: [6.4202, 1.9002, 1.5936, 1.9646],
        b: [3.0387, 0.7426, 31.5472, 85.0886],
        c: 1.1151,
    }, // 13 Al
    CromerMann {
        a: [6.2915, 3.0353, 1.9891, 1.5410],
        b: [2.4386, 32.3337, 0.6785, 81.6937],
        c: 1.1407,
    }, // 14 Si
    CromerMann {
        a: [6.4345, 4.1791, 1.7800, 1.4908],
        b: [1.9067, 27.1570, 0.5260, 68.1645],
        c: 1.1149,
    }, // 15 P
    CromerMann {
        a: [6.9053, 5.2034, 1.4379, 1.5863],
        b: [1.4679, 22.2151, 0.2536, 56.1720],
        c: 0.8669,
    }, // 16 S
    CromerMann {
        a: [11.4604, 7.1964, 6.2556, 1.6455],
        b: [0.0104, 1.1662, 18.5194, 47.7784],
        c: -9.5574,
    }, // 17 Cl
    CromerMann {
        a: [7.4845, 6.7723, 0.6539, 1.6442],
        b: [0.9072, 14.8407, 43.8983, 33.3929],
        c: 1.4445,
    }, // 18 Ar
    CromerMann {
        a: [8.2186, 7.4398, 1.0519, 0.8659],
        b: [12.7949, 0.7748, 213.187, 41.6841],
        c: 1.4228,
    }, // 19 K
    CromerMann {
        a: [8.6266, 7.3873, 1.5899, 1.0211],
        b: [10.4421, 0.6599, 85.7484, 178.437],
        c: 1.3751,
    }, // 20 Ca
    CromerMann {
        a: [9.1890, 7.3679, 1.6409, 1.4680],
        b: [9.0213, 0.5729, 136.108, 51.3531],
        c: 1.3329,
    }, // 21 Sc
    CromerMann {
        a: [9.7595, 7.3558, 1.6991, 1.9021],
        b: [7.8508, 0.5000, 35.6338, 116.105],
        c: 1.2807,
    }, // 22 Ti
    CromerMann {
        a: [10.2971, 7.3511, 2.0703, 2.0571],
        b: [6.8657, 0.4385, 26.8938, 102.478],
        c: 1.2199,
    }, // 23 V
    CromerMann {
        a: [10.6406, 7.3537, 3.3240, 1.4922],
        b: [6.1038, 0.3920, 20.2626, 98.7399],
        c: 1.1832,
    }, // 24 Cr
    CromerMann {
        a: [11.2819, 7.3573, 3.0193, 2.2441],
        b: [5.3409, 0.3432, 17.8674, 83.7543],
        c: 1.0896,
    }, // 25 Mn
    CromerMann {
        a: [11.7695, 7.3573, 3.5222, 2.3045],
        b: [4.7611, 0.3072, 15.3535, 76.8805],
        c: 1.0369,
    }, // 26 Fe
    CromerMann {
        a: [12.2841, 7.3409, 4.0034, 2.3488],
        b: [4.2791, 0.2784, 13.5359, 71.1692],
        c: 1.0118,
    }, // 27 Co
    CromerMann {
        a: [12.8376, 7.2920, 4.4438, 2.3800],
        b: [3.8785, 0.2565, 12.1763, 66.3421],
        c: 1.0341,
    }, // 28 Ni
    CromerMann {
        a: [13.3380, 7.1676, 5.6158, 1.6735],
        b: [3.5828, 0.2470, 11.3966, 64.8126],
        c: 1.1910,
    }, // 29 Cu
    CromerMann {
        a: [14.0743, 7.0318, 5.1652, 2.4100],
        b: [3.2655, 0.2333, 10.3163, 58.7097],
        c: 1.3041,
    }, // 30 Zn
    CromerMann {
        a: [15.2354, 6.7006, 4.3591, 2.9623],
        b: [3.0669, 0.2412, 10.7805, 61.4135],
        c: 1.7189,
    }, // 31 Ga
    CromerMann {
        a: [16.0816, 6.3747, 3.7068, 3.6830],
        b: [2.8509, 0.2516, 11.4468, 54.7625],
        c: 2.1313,
    }, // 32 Ge
    CromerMann {
        a: [16.6723, 6.0701, 3.4313, 4.2779],
        b: [2.6345, 0.2647, 12.9479, 47.7972],
        c: 2.5310,
    }, // 33 As
    CromerMann {
        a: [17.0006, 5.8196, 3.9731, 4.3543],
        b: [2.4098, 0.2726, 15.2372, 43.8163],
        c: 2.8409,
    }, // 34 Se
    CromerMann {
        a: [17.1789, 5.2358, 5.6377, 3.9851],
        b: [2.1723, 16.5796, 0.2609, 41.4328],
        c: 2.9557,
    }, // 35 Br
    CromerMann {
        a: [17.3555, 6.2728, 5.3894, 4.1770],
        b: [1.9384, 16.5623, 0.2261, 39.3972],
        c: 2.8042,
    }, // 36 Kr
    CromerMann {
        a: [17.1784, 9.6435, 5.1399, 1.5292],
        b: [1.7888, 17.3151, 0.2748, 164.934],
        c: 3.4873,
    }, // 37 Rb
    CromerMann {
        a: [17.5663, 9.8184, 5.4220, 2.6694],
        b: [1.5564, 14.0988, 0.1664, 132.376],
        c: 2.5064,
    }, // 38 Sr
    CromerMann {
        a: [17.7760, 10.2946, 5.7262, 3.2658],
        b: [1.4029, 12.8006, 0.1256, 104.354],
        c: 1.9121,
    }, // 39 Y
    CromerMann {
        a: [17.8765, 10.9480, 5.4173, 3.6572],
        b: [1.2762, 11.9160, 0.1176, 87.6627],
        c: 2.0693,
    }, // 40 Zr
    CromerMann {
        a: [17.6142, 12.0144, 4.0418, 3.5334],
        b: [1.1887, 11.7660, 0.2048, 69.7957],
        c: 3.7559,
    }, // 41 Nb
    CromerMann {
        a: [3.7025, 17.2356, 12.8876, 3.7429],
        b: [0.2772, 1.0958, 11.0040, 61.6584],
        c: 4.3875,
    }, // 42 Mo
    CromerMann {
        a: [19.1301, 11.0948, 4.6481, 2.7126],
        b: [0.8643, 8.1949, 25.0390, 113.541],
        c: 5.4042,
    }, // 43 Tc
    CromerMann {
        a: [19.2674, 12.9182, 4.8634, 1.5676],
        b: [0.8085, 8.4347, 24.7997, 94.2928],
        c: 5.3787,
    }, // 44 Ru
    CromerMann {
        a: [19.2957, 14.3501, 4.7343, 1.2892],
        b: [0.7515, 8.2176, 25.8749, 98.6063],
        c: 5.3280,
    }, // 45 Rh
    CromerMann {
        a: [19.3319, 15.5017, 5.2954, 0.6058],
        b: [0.6987, 7.9893, 25.2052, 76.8986],
        c: 5.2659,
    }, // 46 Pd
    CromerMann {
        a: [19.2808, 16.6885, 4.8045, 1.0463],
        b: [0.6446, 7.4726, 24.6605, 99.8156],
        c: 5.1790,
    }, // 47 Ag
    CromerMann {
        a: [19.2214, 17.6444, 4.4610, 1.6029],
        b: [0.5946, 6.9089, 24.7008, 87.4825],
        c: 5.0694,
    }, // 48 Cd
    CromerMann {
        a: [19.1624, 18.5596, 4.2948, 2.0396],
        b: [0.5476, 6.3776, 25.8499, 92.8029],
        c: 4.9391,
    }, // 49 In
    CromerMann {
        a: [19.1889, 19.1005, 4.4585, 2.4663],
        b: [5.8303, 0.5031, 26.8909, 83.9571],
        c: 4.7821,
    }, // 50 Sn
    CromerMann {
        a: [19.6418, 19.0455, 5.0371, 2.6827],
        b: [5.3034, 0.4607, 27.9074, 75.2825],
        c: 4.5909,
    }, // 51 Sb
    CromerMann {
        a: [19.9644, 19.0138, 6.1449, 2.5239],
        b: [4.8174, 0.4209, 28.5284, 70.8404],
        c: 4.3520,
    }, // 52 Te
    CromerMann {
        a: [20.1472, 18.9949, 7.5138, 2.2735],
        b: [4.3470, 0.3814, 27.7660, 66.8776],
        c: 4.0712,
    }, // 53 I
    CromerMann {
        a: [20.2933, 19.0298, 8.9767, 1.9900],
        b: [3.9282, 0.3440, 26.4659, 64.2658],
        c: 3.7118,
    }, // 54 Xe
    CromerMann {
        a: [20.3892, 19.1062, 10.6620, 1.4953],
        b: [3.5690, 0.3107, 24.3879, 213.904],
        c: 3.3352,
    }, // 55 Cs
    CromerMann {
        a: [20.3361, 19.2970, 10.8880, 2.6959],
        b: [3.2160, 0.2756, 20.2073, 167.202],
        c: 2.7731,
    }, // 56 Ba
    CromerMann {
        a: [20.5780, 19.5990, 11.3727, 3.2872],
        b: [2.8494, 0.2485, 18.9722, 134.509],
        c: 2.1467,
    }, // 57 La
    CromerMann {
        a: [21.1671, 19.7695, 11.8513, 3.3305],
        b: [2.8122, 0.2268, 17.6083, 127.113],
        c: 1.8626,
    }, // 58 Ce
    CromerMann {
        a: [22.0440, 19.6697, 12.3856, 2.8243],
        b: [2.7739, 0.2221, 16.7669, 143.644],
        c: 2.0583,
    }, // 59 Pr
    CromerMann {
        a: [22.6845, 19.6847, 12.7740, 2.8513],
        b: [2.6627, 0.2112, 15.8850, 137.903],
        c: 1.9885,
    }, // 60 Nd
    CromerMann {
        a: [23.3405, 19.6870, 13.1234, 2.8850],
        b: [2.5627, 0.2010, 15.1003, 133.297],
        c: 1.9469,
    }, // 61 Pm
    CromerMann {
        a: [24.0042, 19.4258, 13.4396, 2.8962],
        b: [2.4316, 0.2016, 14.5313, 129.936],
        c: 2.2163,
    }, // 62 Sm
    CromerMann {
        a: [24.6274, 19.0886, 13.7603, 2.9204],
        b: [2.3029, 0.2054, 13.9722, 126.156],
        c: 2.5858,
    }, // 63 Eu
    CromerMann {
        a: [25.0709, 19.0798, 13.8518, 3.5454],
        b: [2.1723, 0.1977, 13.4285, 101.976],
        c: 2.4352,
    }, // 64 Gd
    CromerMann {
        a: [25.7929, 18.6227, 14.4800, 2.9612],
        b: [2.0757, 0.2028, 12.7707, 118.436],
        c: 3.1257,
    }, // 65 Tb
    CromerMann {
        a: [26.5070, 18.2995, 14.7733, 2.9765],
        b: [1.9725, 0.2022, 12.2389, 115.656],
        c: 3.4263,
    }, // 66 Dy
    CromerMann {
        a: [26.9073, 18.1806, 14.9502, 3.0155],
        b: [1.8832, 0.1981, 11.7975, 112.163],
        c: 3.9288,
    }, // 67 Ho
    CromerMann {
        a: [27.5150, 17.8788, 15.2720, 3.0389],
        b: [1.7873, 0.1973, 11.3292, 108.926],
        c: 4.2775,
    }, // 68 Er
    CromerMann {
        a: [28.1173, 17.5293, 15.5819, 3.0631],
        b: [1.6967, 0.1980, 10.8920, 106.038],
        c: 4.6904,
    }, // 69 Tm
    CromerMann {
        a: [28.6641, 17.2535, 15.8062, 3.0810],
        b: [1.6138, 0.1966, 10.4832, 103.578],
        c: 5.1765,
    }, // 70 Yb
    CromerMann {
        a: [28.9720, 17.3025, 15.9482, 3.6334],
        b: [1.5396, 0.1920, 10.0970, 86.1030],
        c: 5.1250,
    }, // 71 Lu
    CromerMann {
        a: [29.1440, 15.1726, 14.7586, 4.3001],
        b: [1.8326, 12.2661, 0.2894, 70.2545],
        c: 8.6132,
    }, // 72 Hf
    CromerMann {
        a: [29.2024, 15.2293, 14.5135, 4.7649],
        b: [1.7358, 10.7285, 0.2643, 62.9277],
        c: 9.2773,
    }, // 73 Ta
    CromerMann {
        a: [29.0818, 15.4300, 14.4327, 5.1198],
        b: [1.7203, 9.2259, 0.3217, 57.0560],
        c: 9.8875,
    }, // 74 W
    CromerMann {
        a: [28.7621, 15.7189, 14.5564, 5.4417],
        b: [1.7255, 8.0949, 0.3712, 52.0861],
        c: 10.4720,
    }, // 75 Re
    CromerMann {
        a: [28.1894, 16.1550, 14.9305, 5.6759],
        b: [1.7510, 7.1825, 0.4210, 48.2914],
        c: 10.9949,
    }, // 76 Os
    CromerMann {
        a: [27.3049, 16.7296, 15.6115, 5.8338],
        b: [1.7975, 6.4258, 0.4648, 45.2809],
        c: 11.4660,
    }, // 77 Ir
    CromerMann {
        a: [27.0059, 17.7639, 15.7131, 5.7837],
        b: [1.5129, 8.8117, 0.4246, 38.6103],
        c: 11.6883,
    }, // 78 Pt
    CromerMann {
        a: [16.8819, 18.5913, 25.5582, 5.8600],
        b: [0.4611, 8.6216, 1.4826, 36.3956],
        c: 12.0658,
    }, // 79 Au
    CromerMann {
        a: [20.6809, 19.0417, 21.6575, 5.9676],
        b: [0.5450, 8.4484, 1.5729, 38.3246],
        c: 12.6089,
    }, // 80 Hg
    CromerMann {
        a: [29.9369, 19.6552, 13.7845, 5.0169],
        b: [1.2698, 7.8291, 0.2528, 56.4041],
        c: 12.5673,
    }, // 81 Tl
    CromerMann {
        a: [31.0617, 13.0637, 18.4420, 5.9696],
        b: [0.6902, 2.3576, 8.6180, 47.2579],
        c: 13.4118,
    }, // 82 Pb
    CromerMann {
        a: [33.3689, 12.9510, 16.5877, 6.4692],
        b: [0.7040, 2.9238, 8.7937, 48.0093],
        c: 13.5782,
    }, // 83 Bi
    CromerMann {
        a: [34.6789, 15.5540, 13.3806, 6.7224],
        b: [0.7419, 8.2102, 2.9364, 46.8497],
        c: 13.6197,
    }, // 84 Po
    CromerMann {
        a: [35.3163, 15.8679, 13.4622, 6.6502],
        b: [0.7616, 7.8980, 2.9901, 45.6540],
        c: 13.6612,
    }, // 85 At
    CromerMann {
        a: [35.8037, 16.4106, 13.3775, 6.7016],
        b: [0.7851, 7.6746, 2.9951, 44.3248],
        c: 13.6626,
    }, // 86 Rn
    CromerMann {
        a: [36.0402, 17.9056, 13.0056, 6.1972],
        b: [0.7888, 7.4543, 3.0462, 57.1726],
        c: 13.8065,
    }, // 87 Fr
    CromerMann {
        a: [36.1103, 19.3360, 12.6900, 6.0886],
        b: [0.7950, 7.2116, 3.0650, 68.4295],
        c: 13.7330,
    }, // 88 Ra
    CromerMann {
        a: [36.2248, 20.5250, 12.4418, 6.1354],
        b: [0.7990, 6.9533, 3.0641, 62.6620],
        c: 13.6317,
    }, // 89 Ac
    CromerMann {
        a: [36.4790, 21.5223, 12.2636, 6.2266],
        b: [0.8075, 6.7007, 3.0771, 57.5425],
        c: 13.4673,
    }, // 90 Th
    CromerMann {
        a: [36.7168, 22.8467, 11.7975, 6.2389],
        b: [0.8180, 6.5356, 3.0933, 55.1463],
        c: 13.3600,
    }, // 91 Pa
    CromerMann {
        a: [36.0228, 23.4128, 14.9491, 4.1880],
        b: [0.5293, 3.3253, 16.0927, 100.613],
        c: 13.3966,
    }, // 92 U
    CromerMann {
        a: [36.5023, 24.3919, 14.6660, 4.1610],
        b: [0.5179, 3.2498, 15.6500, 99.6400],
        c: 13.2485,
    }, // 93 Np
    CromerMann {
        a: [37.2430, 25.0051, 14.4167, 4.0856],
        b: [0.5067, 3.1720, 15.2030, 98.5400],
        c: 13.2200,
    }, // 94 Pu
    CromerMann {
        a: [37.9052, 25.6728, 14.1220, 4.0211],
        b: [0.4958, 3.0952, 14.7780, 97.4200],
        c: 13.2500,
    }, // 95 Am
    CromerMann {
        a: [38.4900, 26.2500, 13.9500, 4.0500],
        b: [0.4850, 3.0200, 14.3500, 94.2000],
        c: 13.2300,
    }, // 96 Cm
    CromerMann {
        a: [39.1000, 26.8200, 13.7800, 3.9800],
        b: [0.4750, 2.9500, 13.9500, 93.0000],
        c: 13.2900,
    }, // 97 Bk
    CromerMann {
        a: [39.7200, 27.3800, 13.6000, 3.9500],
        b: [0.4650, 2.8800, 13.5600, 91.8000],
        c: 13.3200,
    }, // 98 Cf
];

/// Cromer-Mann atomic scattering factor `f0(s)` with `s = sin(theta) / lambda`.
pub fn atomic_form_factor(z: i32, s: f64) -> f64 {
    if z <= 0 {
        return 0.0;
    }
    let s2 = s * s;
    if z <= 98 {
        let cm = &CROMER_MANN[z as usize];
        let mut f = cm.c;
        for i in 0..4 {
            f += cm.a[i] * (-cm.b[i] * s2).exp();
        }
        return f.max(0.0);
    }
    // Transuranics (Z > 98): scale the Cf curve smoothly by Z/98.
    let cm = &CROMER_MANN[98];
    let mut f = cm.c;
    for i in 0..4 {
        f += cm.a[i] * (-cm.b[i] * s2).exp();
    }
    (f * (z as f64 / 98.0)).max(0.0)
}

#[inline]
fn safe_sin_theta_over_lambda(inv_d: f64) -> f64 {
    0.5 * inv_d
}

/// Total scatterer-evaluation budget for one powder pattern (audit IN-03).
const XRD_WORK_BUDGET: u128 = 120_000_000;
/// Hard cap on the Miller index range explored by SAED.
const SAED_MAX_INDEX: i32 = 32;
/// Total scatterer-evaluation budget for one SAED simulation (audit IN-03).
const SAED_WORK_BUDGET: u128 = 60_000_000;
/// Pair-evaluation budget for one RDF (audit IN-03); the sampling stride is
/// widened when the cell is too large to stay inside it.
const RDF_PAIR_BUDGET: u128 = 2_000_000;
/// Candidate-lattice-shift budget for one RDF (audit IN-03). Normal crystals
/// need a handful of shifts per pair; this only bounds pathological cells
/// whose lattice is far smaller than the pair cutoff.
const RDF_SHIFT_BUDGET: u128 = 20_000_000;
/// Upper bound on the explicit shift box for one RDF pair (same cap as
/// `Cell::enumerate_shifts`).
const RDF_SHIFT_BOX_CELLS: i64 = 4_000_000;
/// Shift clamp for the RDF image search (same as the cell primitive).
const RDF_MAX_SHIFT: f64 = 1.0e9;
/// Maximum number of ligand directions fed into angle statistics.
const MAX_CLASSIFY_DIRECTIONS: usize = 64;

// ------------------------------------------------------------------ PXRD

/// Clamps a parameter into `[lo, hi]`; non-finite values fall back to `lo` so
/// NaN/infinity can never poison the numeric pipeline.
#[inline]
fn clamp_param(value: f64, lo: f64, hi: f64) -> f64 {
    if value.is_finite() {
        clamp_f64(value, lo, hi)
    } else {
        lo
    }
}

#[inline]
fn clamp01(value: f64, lo: f64, hi: f64) -> f64 {
    clamp_param(value, lo, hi)
}

struct SpeciesGroup {
    z: i32,
    /// Fractional coordinates pre-scaled to radians: `2*pi*(x, y, z)`.
    px: Vec<f64>,
    py: Vec<f64>,
    pz: Vec<f64>,
    /// Per-atom phase rotation for one `l` step: `(cos, sin)(2*pi*z)`.
    rot_c: Vec<f64>,
    rot_s: Vec<f64>,
    /// `cos` / `sin` of the current reflection phase for every atom; advanced
    /// by rotation along the `l` row instead of calling `sin_cos` per atom.
    cos_v: Vec<f64>,
    sin_v: Vec<f64>,
    occ: Vec<f64>,
    biso: Vec<f64>,
    uniform_biso: bool,
    common_biso: f64,
}

struct RawReflection {
    h: i32,
    k: i32,
    l: i32,
    two_theta: f64,
    d_spacing: f64,
    raw_intensity: f64,
    abs_f: f64,
    mult: i32,
}

fn biso_for_atom(structure: &Structure, atom: &Atom, default_biso: f64) -> f64 {
    let mut biso = default_biso;
    if atom.site < structure.sites.len() {
        let site = &structure.sites[atom.site];
        if site.has_uiso && site.uiso > 0.0 && site.uiso < 2.0 {
            biso = 8.0 * PI * PI * site.uiso;
        }
    }
    biso
}

/// Computes a powder X-ray diffraction pattern with a pseudo-Voigt profile.
pub fn compute_powder_xrd(structure: &Structure, params: &XrdParams) -> XrdPattern {
    let mut out = XrdPattern::default();
    let lambda = clamp01(params.wavelength, 0.05, 10.0);
    let t_min = clamp01(params.two_theta_min, 1.0, 170.0);
    let t_max = clamp01(params.two_theta_max, t_min + 1.0, 175.0);
    let step = clamp01(params.profile_step, 0.02, 1.0);
    out.wavelength = lambda;
    out.two_theta_min = t_min;
    out.two_theta_max = t_max;
    out.profile_step = step;

    let n_profile = ((t_max - t_min) / step).floor() as i64 + 1;
    out.profile = vec![0.0f32; n_profile.max(1) as usize];

    if !structure.cell.valid || structure.atoms.is_empty() || !structure.periodic {
        return out;
    }

    let cell = &structure.cell;
    let a_star = cell.reciprocal_vector(0);
    let b_star = cell.reciprocal_vector(1);
    let c_star = cell.reciprocal_vector(2);

    let sin_max = (0.5 * t_max * DEG_TO_RAD).sin();
    let sin_min = (0.5 * t_min * DEG_TO_RAD).sin();
    let inv_d_max = (2.0 * sin_max) / lambda;
    let inv_d_min = (2.0 * sin_min) / lambda;
    let inv_d_max_sq = inv_d_max * inv_d_max;
    let inv_d_min_sq = inv_d_min * inv_d_min;

    // Exact Miller index bounds: |h| <= a * |G|_max because h = a . G.
    // Bounded before the integer conversion so extreme/non-finite cell edges
    // can never overflow; non-finite arguments fall back to the reference's
    // saturating result of 1.
    let index_bound = |length: f64| -> i32 {
        let product = length * inv_d_max;
        if product.is_nan() {
            return 1;
        }
        let bound = product.floor().min(64.0);
        (bound as i64 + 1).min(64) as i32
    };
    let h_max = index_bound(cell.a);
    let k_max = index_bound(cell.b);
    let l_max = index_bound(cell.c);

    let default_biso = if params.default_biso.is_finite() {
        clamp_f64(params.default_biso, 0.0, 20.0)
    } else {
        0.5
    };
    let two_pi = 2.0 * PI;
    let mut groups: Vec<SpeciesGroup> = Vec::new();
    for atom in &structure.atoms {
        if atom.z <= 0 || !(atom.occupancy > 0.0) {
            continue;
        }
        let biso = biso_for_atom(structure, atom, default_biso);
        let index = match groups.iter().position(|g| g.z == atom.z) {
            Some(index) => {
                if (biso - groups[index].common_biso).abs() > 1e-9 {
                    groups[index].uniform_biso = false;
                }
                index
            }
            None => {
                groups.push(SpeciesGroup {
                    z: atom.z,
                    px: Vec::new(),
                    py: Vec::new(),
                    pz: Vec::new(),
                    rot_c: Vec::new(),
                    rot_s: Vec::new(),
                    cos_v: Vec::new(),
                    sin_v: Vec::new(),
                    occ: Vec::new(),
                    biso: Vec::new(),
                    uniform_biso: true,
                    common_biso: biso,
                });
                groups.len() - 1
            }
        };
        let group = &mut groups[index];
        group.px.push(two_pi * atom.frac.x);
        group.py.push(two_pi * atom.frac.y);
        group.pz.push(two_pi * atom.frac.z);
        group.occ.push(atom.occupancy as f64);
        group.biso.push(biso);
    }
    if groups.is_empty() {
        return out;
    }
    // Per-atom l-step rotation factors and scratch vectors for the phase
    // recurrence (one `sin_cos` per atom and k-row instead of per reflection).
    for group in &mut groups {
        let n_at = group.pz.len();
        group.rot_c.reserve(n_at);
        group.rot_s.reserve(n_at);
        for &pz in &group.pz {
            let (sin_z, cos_z) = pz.sin_cos();
            group.rot_c.push(cos_z);
            group.rot_s.push(sin_z);
        }
        group.cos_v = vec![0.0; n_at];
        group.sin_v = vec![0.0; n_at];
    }

    // Security budget (audit IN-03): each tested reflection costs one
    // evaluation per scattering atom. The cost of a whole h-slice is
    // pre-checked against the remaining budget BEFORE the slice is computed
    // (audit R-4), so an over-budget slice is never started and the work can
    // never overshoot by a full slice. `truncated` is set when a slice is
    // refused.
    let scatterers: usize = groups.iter().map(|g| g.px.len()).sum();
    let scatterers = scatterers.max(1) as u128;

    let mut raw: Vec<RawReflection> = Vec::new();
    let mut tested: usize = 0;

    // Sequential path (identical results to the work-stealing path; the
    // reference engine parallelises only as an optimisation).
    let mut truncate = false;
    let k_span = 2i64 * k_max as i64 + 1;
    let l_span = 2i64 * l_max as i64 + 1;
    for h in 0..=h_max {
        if truncate {
            break;
        }
        let k_start = if h == 0 { 0 } else { -k_max };
        // Grid points (k, l) this h-slice would test before any reflection cap.
        let slice_positions: i64 = if h == 0 {
            l_max as i64 + (k_max as i64) * l_span
        } else {
            k_span * l_span
        };
        let slice_positions = slice_positions.max(0) as u128;
        let spent = (tested as u128).saturating_mul(scatterers);
        let remaining_budget = XRD_WORK_BUDGET.saturating_sub(spent);
        if slice_positions.saturating_mul(scatterers) > remaining_budget {
            truncate = true;
            break;
        }
        let gh = a_star * h as f64;
        let hf = h as f64;
        let remaining = params.max_reflections.saturating_sub(tested);
        let mut slice_tested: usize = 0;
        let mut exceeded = false;
        'slices: for k in k_start..=k_max {
            let ghk = gh + b_star * k as f64;
            let kf = k as f64;
            let l_start = if h == 0 && k == 0 { 1 } else { -l_max };
            if l_start > l_max {
                continue;
            }
            let row_positions = (l_max - l_start + 1) as usize;
            // Analytic l range that can lie inside the Ewald sphere
            // |ghk + c* l|^2 <= inv_d_max^2 (a convex quadratic in l). Every
            // grid point of the row still counts towards `slice_tested` and
            // the reflection cap, but only the candidate range is evaluated and
            // the phase recurrence starts at its first l.
            let (l_first, l_last) = {
                let a_quad = c_star.length_sq();
                let b_quad = 2.0 * ghk.dot(c_star);
                let c_quad = ghk.length_sq() - inv_d_max_sq;
                if !a_quad.is_finite() || !b_quad.is_finite() || !c_quad.is_finite() {
                    // Degenerate numerics: evaluate the full row and let the
                    // exact g2 test decide (never skips a candidate).
                    (l_start as i64, l_max as i64)
                } else if !(a_quad > 0.0) {
                    (l_max as i64 + 1, l_max as i64) // empty range
                } else {
                    let disc = b_quad * b_quad - 4.0 * a_quad * c_quad;
                    if !(disc >= 0.0) {
                        (l_max as i64 + 1, l_max as i64) // empty range
                    } else {
                        let root = disc.sqrt();
                        let lo_f = (-b_quad - root) / (2.0 * a_quad);
                        let hi_f = (-b_quad + root) / (2.0 * a_quad);
                        // Generous padding absorbs cancellation in the root
                        // formula for very long axes; extra candidates are
                        // rejected by the exact g2 test inside the loop.
                        let pad = 1e-7 * (hi_f - lo_f).abs().max(1.0) + 1e-9;
                        let first_f = (lo_f - pad).max(l_start as f64);
                        let last_f = (hi_f + pad).min(l_max as f64);
                        let first = if first_f <= l_start as f64 {
                            l_start as i64
                        } else if first_f > l_max as f64 {
                            l_max as i64 + 1
                        } else {
                            first_f.ceil() as i64
                        };
                        let last = if last_f >= l_max as f64 {
                            l_max as i64
                        } else if last_f < l_start as f64 {
                            l_start as i64 - 1
                        } else {
                            last_f.floor() as i64
                        };
                        (first, last)
                    }
                }
            };
            if l_first > l_last {
                // Row entirely outside the sphere: account for its grid points
                // (the reflection cap may still cut inside the row) and skip.
                if slice_tested + row_positions > remaining {
                    slice_tested = remaining + 1;
                    exceeded = true;
                    break 'slices;
                }
                slice_tested += row_positions;
                continue;
            }
            // Grid points before the candidate range are counted, not evaluated.
            let prefix = (l_first - l_start as i64) as usize;
            if slice_tested + prefix > remaining {
                slice_tested = remaining + 1;
                exceeded = true;
                break 'slices;
            }
            slice_tested += prefix;
            // Exact phases at the first candidate l; later l values are reached
            // by rotating the stored (cos, sin) by 2*pi*z.
            let lf0 = l_first as f64;
            for group in &mut groups {
                let n_at = group.px.len();
                for i in 0..n_at {
                    let phase = hf * group.px[i] + kf * group.py[i] + lf0 * group.pz[i];
                    let (sin_v, cos_v) = phase.sin_cos();
                    group.sin_v[i] = sin_v;
                    group.cos_v[i] = cos_v;
                }
            }
            for l in l_first..=l_last {
                slice_tested += 1;
                if slice_tested > remaining {
                    exceeded = true;
                    break 'slices;
                }
                if l != l_first {
                    for group in &mut groups {
                        let n_at = group.px.len();
                        for i in 0..n_at {
                            let c = group.cos_v[i];
                            let s = group.sin_v[i];
                            let cz = group.rot_c[i];
                            let sz = group.rot_s[i];
                            group.cos_v[i] = c * cz - s * sz;
                            group.sin_v[i] = s * cz + c * sz;
                        }
                    }
                }
                let g = ghk + c_star * l as f64;
                let g2 = g.length_sq();
                if g2 < inv_d_min_sq || g2 > inv_d_max_sq || g2 < 1e-12 {
                    continue;
                }
                let inv_d = g2.sqrt();
                let s = safe_sin_theta_over_lambda(inv_d);
                let sin_theta = s * lambda;
                if sin_theta >= 1.0 - 1e-9 || sin_theta <= 1e-9 {
                    continue;
                }
                let mut re = 0.0;
                let mut im = 0.0;
                let s2 = s * s;
                for group in &groups {
                    let f0 = atomic_form_factor(group.z, s);
                    if f0 <= 1e-9 {
                        continue;
                    }
                    let n_at = group.px.len();
                    let mut gre = 0.0;
                    let mut gim = 0.0;
                    if group.uniform_biso {
                        let dw = (-group.common_biso * s2).exp();
                        for i in 0..n_at {
                            let w = group.occ[i];
                            gre += w * group.cos_v[i];
                            gim += w * group.sin_v[i];
                        }
                        let scale = f0 * dw;
                        re += scale * gre;
                        im += scale * gim;
                    } else {
                        for i in 0..n_at {
                            let w = group.occ[i] * (-group.biso[i] * s2).exp();
                            gre += w * group.cos_v[i];
                            gim += w * group.sin_v[i];
                        }
                        re += f0 * gre;
                        im += f0 * gim;
                    }
                }
                let f2 = re * re + im * im;
                if f2 < 1e-7 {
                    continue; // systematic absence
                }
                let theta = sin_theta.asin();
                let two_theta_rad = 2.0 * theta;
                let cos2t = two_theta_rad.cos();
                let cos_t = theta.cos();
                let lp = (1.0 + cos2t * cos2t) / (sin_theta * sin_theta * cos_t).max(1e-9);
                let intensity = 2.0 * f2 * lp;
                raw.push(RawReflection {
                    h,
                    k,
                    l: l as i32,
                    two_theta: two_theta_rad * RAD_TO_DEG,
                    d_spacing: 1.0 / inv_d,
                    raw_intensity: intensity,
                    abs_f: f2.sqrt(),
                    mult: 2,
                });
            }
            // Grid points after the candidate range are counted, not evaluated.
            let suffix = (l_max as i64 - l_last) as usize;
            if slice_tested + suffix > remaining {
                slice_tested = remaining + 1;
                exceeded = true;
                break 'slices;
            }
            slice_tested += suffix;
        }
        tested = tested.saturating_add(slice_tested);
        if exceeded {
            truncate = true;
        }
    }
    out.reflections_tested = tested;
    out.truncated = truncate;
    if raw.is_empty() {
        return out;
    }

    // Sort by 2*theta and merge equivalent reflections within 0.02 degrees.
    raw.sort_by(|a, b| {
        if (a.two_theta - b.two_theta).abs() > 1e-6 {
            a.two_theta
                .partial_cmp(&b.two_theta)
                .unwrap_or(std::cmp::Ordering::Equal)
        } else if a.h != b.h {
            b.h.cmp(&a.h)
        } else if a.k != b.k {
            b.k.cmp(&a.k)
        } else {
            b.l.cmp(&a.l)
        }
    });

    let prefer_representative = |h1: i32, k1: i32, l1: i32, h2: i32, k2: i32, l2: i32| -> bool {
        let neg1 = (h1 < 0) as i32 + (k1 < 0) as i32 + (l1 < 0) as i32;
        let neg2 = (h2 < 0) as i32 + (k2 < 0) as i32 + (l2 < 0) as i32;
        if neg1 != neg2 {
            return neg1 < neg2;
        }
        if h1 != h2 {
            return h1 > h2;
        }
        if k1 != k2 {
            return k1 > k2;
        }
        l1 > l2
    };

    let mut merged: Vec<XrdPeak> = Vec::with_capacity(raw.len() / 4 + 16);
    for r in &raw {
        if let Some(dst) = merged.last_mut() {
            if (r.two_theta - dst.two_theta).abs() < 0.020 {
                let w0 = dst.raw_intensity;
                let w1 = r.raw_intensity;
                let w_sum = w0 + w1;
                if w_sum > 0.0 {
                    dst.two_theta = (dst.two_theta * w0 + r.two_theta * w1) / w_sum;
                }
                dst.raw_intensity = w_sum;
                dst.multiplicity += r.mult;
                dst.structure_factor = dst.structure_factor.max(r.abs_f);
                if prefer_representative(r.h, r.k, r.l, dst.h, dst.k, dst.l) {
                    dst.h = r.h;
                    dst.k = r.k;
                    dst.l = r.l;
                }
                dst.d_spacing = lambda / (2.0 * (0.5 * dst.two_theta * DEG_TO_RAD).sin());
                continue;
            }
        }
        merged.push(XrdPeak {
            h: r.h,
            k: r.k,
            l: r.l,
            multiplicity: r.mult,
            two_theta: r.two_theta,
            d_spacing: r.d_spacing,
            intensity: 0.0,
            raw_intensity: r.raw_intensity,
            structure_factor: r.abs_f,
        });
    }

    let mut max_i = 0.0f64;
    for peak in &merged {
        max_i = max_i.max(peak.raw_intensity);
    }
    if max_i <= 1e-12 {
        return out;
    }
    let scale = 100.0 / max_i;
    out.peaks.reserve(merged.len());
    for mut peak in merged {
        peak.intensity = peak.raw_intensity * scale;
        if peak.intensity >= params.min_relative_intensity {
            out.peaks.push(peak);
        }
    }

    // Synthesize the continuous pseudo-Voigt diffraction profile.
    let eta = clamp01(params.eta, 0.0, 1.0);
    let fwhm_base = clamp01(params.fwhm, 0.04, 3.0);
    let ln2 = 2.0f64.ln();
    let mut accum = vec![0.0f64; out.profile.len()];
    for peak in &out.peaks {
        let tan_t = (0.5 * peak.two_theta * DEG_TO_RAD).tan();
        let gamma = fwhm_base * (1.0 + 0.08 * tan_t * tan_t).sqrt();
        let half_w = 0.5 * gamma;
        let inv_half_w2 = 1.0 / (half_w * half_w).max(1e-9);
        let window = gamma * 6.5;
        let len = accum.len() as i64;
        let i0 = (((peak.two_theta - window - t_min) / step).floor() as i64).max(0);
        let i1 = (((peak.two_theta + window - t_min) / step).ceil() as i64).min(len - 1);
        let mut i = i0;
        while i <= i1 {
            let x = t_min + i as f64 * step;
            let dx = x - peak.two_theta;
            let dx2 = dx * dx;
            let gauss = (-ln2 * dx2 * inv_half_w2).exp();
            let lorentz = 1.0 / (1.0 + dx2 * inv_half_w2);
            accum[i as usize] += peak.intensity * ((1.0 - eta) * gauss + eta * lorentz);
            i += 1;
        }
    }
    let mut max_prof = 0.0f64;
    for value in &accum {
        max_prof = max_prof.max(*value);
    }
    if max_prof > 1e-12 {
        let prof_scale = 100.0 / max_prof;
        for i in 0..accum.len() {
            out.profile[i] = (accum[i] * prof_scale) as f32;
        }
    }
    out
}

/// Formats a float like C++ `std::ostream` default formatting at precision 6.
fn format_stream_default(value: f64) -> String {
    if !value.is_finite() {
        return format!("{}", value);
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let precision = 6usize;
    let sci = format!("{:.*e}", precision - 1, value);
    let Some((mantissa, exponent_text)) = sci.split_once('e') else {
        return sci;
    };
    let exponent: i32 = exponent_text.parse().unwrap_or(0);
    if exponent < -4 || exponent >= precision as i32 {
        let mut mantissa = mantissa.to_string();
        if mantissa.contains('.') {
            while mantissa.ends_with('0') {
                mantissa.pop();
            }
            if mantissa.ends_with('.') {
                mantissa.pop();
            }
        }
        let sign = if exponent < 0 { '-' } else { '+' };
        format!("{}e{}{:02}", mantissa, sign, exponent.abs())
    } else {
        let decimals = (precision as i32 - 1 - exponent).max(0) as usize;
        let mut fixed = format!("{:.*}", decimals, value);
        if fixed.contains('.') {
            while fixed.ends_with('0') {
                fixed.pop();
            }
            if fixed.ends_with('.') {
                fixed.pop();
            }
        }
        fixed
    }
}

/// Serializes the pattern as CSV: a comment header, the peak table, then the
/// continuous normalised profile.
fn build_xrd_csv(pattern: &XrdPattern) -> String {
    let mut text = String::new();
    text.push_str("# crystal++ Powder XRD Pattern\n");
    text.push_str(&format!(
        "# Wavelength_A,{}\n",
        format_stream_default(pattern.wavelength)
    ));
    text.push_str(&format!(
        "# 2Theta_Range_deg,{},{}\n",
        format_stream_default(pattern.two_theta_min),
        format_stream_default(pattern.two_theta_max)
    ));
    text.push_str("# --- Peak Table ---\n");
    text.push_str("2Theta_deg,d_A,h,k,l,Multiplicity,Intensity_rel,AbsF\n");
    for p in &pattern.peaks {
        text.push_str(&format!(
            "{:.4},{:.5},{},{},{},{},{:.3},{:.3}\n",
            p.two_theta,
            p.d_spacing,
            p.h,
            p.k,
            p.l,
            p.multiplicity,
            p.intensity,
            p.structure_factor
        ));
    }
    text.push_str("\n# --- Continuous Profile ---\n");
    text.push_str("2Theta_deg,Intensity_rel\n");
    for (i, value) in pattern.profile.iter().enumerate() {
        let tt = pattern.two_theta_min + i as f64 * pattern.profile_step;
        text.push_str(&format!("{:.3},{:.4}\n", tt, *value as f64));
    }
    text
}

/// Counter used to build unique temp-file names for atomic writes.
static ATOMIC_WRITE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to `path` atomically (security review R-2): a uniquely named
/// temp file in the same directory is created with `create_new`, fully written,
/// flushed and synced, then renamed over the destination. On any failure the
/// temp file is removed and a pre-existing destination is left untouched.
fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("empty path".to_string());
    }
    let file_name = match path.file_name() {
        Some(name) if !name.is_empty() => name.to_os_string(),
        _ => return Err("could not open output file".to_string()),
    };
    let parent: PathBuf = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let pid = std::process::id();
    // Retry only when a colliding temp name already exists (create_new).
    for _ in 0..16 {
        let counter = ATOMIC_WRITE_COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut temp_name = OsString::from(".");
        temp_name.push(&file_name);
        temp_name.push(format!(".tmp-{pid}-{counter}"));
        let temp_path = parent.join(temp_name);
        let file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp_path)
        {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("could not open output file".to_string()),
        };
        let mut file = file;
        let written = file
            .write_all(bytes)
            .and_then(|_| file.flush())
            .and_then(|_| file.sync_all());
        drop(file);
        if written.is_err() {
            let _ = std::fs::remove_file(&temp_path);
            return Err("write failed".to_string());
        }
        return match std::fs::rename(&temp_path, path) {
            Ok(()) => Ok(()),
            Err(_) => {
                let _ = std::fs::remove_file(&temp_path);
                Err("write failed".to_string())
            }
        };
    }
    Err("could not open output file".to_string())
}

/// Writes the pattern as CSV: a comment header, the peak table, then the
/// continuous normalised profile. The destination is replaced atomically.
pub fn export_xrd_csv(pattern: &XrdPattern, path: &std::path::Path) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("empty path".to_string());
    }
    let text = build_xrd_csv(pattern);
    write_bytes_atomic(path, text.as_bytes())
}

// ------------------------------------------------------------------ RDF
#[derive(Clone, Debug)]
pub struct RdfParams {
    pub r_min: f64,
    pub r_max: f64,
    pub bins: usize,
    pub sigma: f64,
}

impl Default for RdfParams {
    fn default() -> Self {
        Self {
            r_min: 0.5,
            r_max: 8.0,
            bins: 150,
            sigma: 0.06,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RdfResult {
    pub r_min: f64,
    pub r_max: f64,
    pub r: Vec<f32>,
    pub g: Vec<f32>,
    pub max_g: f32,
    pub first_peak_r: f32,
}

/// Bounds of the lattice-shift box for one RDF pair. Replicates
/// `Cell::enumerate_shifts` (same reciprocal-length margins, `±1e9` clamp and
/// 4M-cell box cap) so the pair scan stays allocation-free and needs no sort.
fn rdf_shift_bounds(recip_len: &[f64; 3], fd: DVec3, radius: f64) -> ([i64; 3], [i64; 3]) {
    let mut lo = [0i64; 3];
    let mut hi = [0i64; 3];
    let f = [fd.x, fd.y, fd.z];
    for axis in 0..3 {
        let bound = (radius + 1e-9) * recip_len[axis] + 1e-9;
        let center = -f[axis];
        if !center.is_finite() || !bound.is_finite() {
            lo[axis] = 0;
            hi[axis] = 0;
            continue;
        }
        let lo_val = clamp_f64((center - bound).ceil(), -RDF_MAX_SHIFT, RDF_MAX_SHIFT);
        let hi_val = clamp_f64((center + bound).floor(), -RDF_MAX_SHIFT, RDF_MAX_SHIFT);
        lo[axis] = lo_val as i64;
        hi[axis] = hi_val as i64;
        if hi[axis] < lo[axis] {
            let snapped = clamp_f64(center, -RDF_MAX_SHIFT, RDF_MAX_SHIFT).round() as i64;
            lo[axis] = snapped;
            hi[axis] = snapped;
        }
    }
    // Cap the box exactly like the cell primitive.
    loop {
        let nx = (hi[0] - lo[0]) as f64 + 1.0;
        let ny = (hi[1] - lo[1]) as f64 + 1.0;
        let nz = (hi[2] - lo[2]) as f64 + 1.0;
        if nx * ny * nz <= RDF_SHIFT_BOX_CELLS as f64 {
            break;
        }
        let mut shrunk = false;
        for axis in 0..3 {
            let width = hi[axis] - lo[axis] + 1;
            if width <= 1 {
                continue;
            }
            let keep = (width / 2).max(1);
            let trim = (width - keep) / 2;
            lo[axis] += trim;
            hi[axis] -= width - keep - trim;
            shrunk = true;
        }
        if !shrunk {
            break;
        }
    }
    (lo, hi)
}

/// Computes the radial distribution function g(r) and the first coordination
/// shell radius.
pub fn compute_rdf(structure: &Structure, params: &RdfParams) -> RdfResult {
    let mut out = RdfResult::default();
    let r_min = clamp_param(params.r_min, 0.1, 4.0);
    let r_max = clamp_param(params.r_max, r_min + 1.0, 15.0);
    let bins = params.bins.clamp(24, 512);
    let dr = (r_max - r_min) / bins as f64;
    out.r_min = r_min;
    out.r_max = r_max;
    out.r = vec![0.0f32; bins];
    out.g = vec![0.0f32; bins];
    for i in 0..bins {
        out.r[i] = (r_min + (i as f64 + 0.5) * dr) as f32;
    }

    let n = structure.atoms.len();
    if n == 0 {
        return out;
    }
    let periodic = structure.cell.valid && structure.periodic && structure.cell.volume > 1e-6;
    let cell = &structure.cell;

    // Limit heavy O(N^2) work for huge cells by sampling atoms uniformly, and
    // widen the stride further so the sampled-pair count stays inside the
    // audit IN-03 pair budget.
    let mut stride = (n / 256).max(1);
    let n128 = n as u128;
    let needed = (n128
        .saturating_mul(n128)
        .saturating_add(RDF_PAIR_BUDGET - 1))
        / RDF_PAIR_BUDGET;
    if needed > stride as u128 {
        stride = needed.min(usize::MAX as u128) as usize;
    }
    stride = stride.max(1);
    let mut sampled_atoms = 0usize;
    let mut hist = vec![0.0f64; bins];
    let mut first_peak_min = 1e9f64;
    // Non-finite / extreme broadening would make the shift search unbounded.
    let sigma = clamp_param(params.sigma, 0.0, 5.0);
    let cutoff = r_max + 3.0 * sigma;

    let cart: Vec<DVec3> = structure
        .atoms
        .iter()
        .map(|a| {
            if periodic {
                cell.to_cart(a.frac)
            } else {
                a.cart
            }
        })
        .collect();

    // Periodic image search data (bounded, allocation-free inline scan below).
    let av = cell.av;
    let bv = cell.bv;
    let cv = cell.cv;
    let to_frac = cell.to_frac;
    let recip_len_raw = [
        cell.reciprocal_vector(0).length(),
        cell.reciprocal_vector(1).length(),
        cell.reciprocal_vector(2).length(),
    ];
    let limit_sq = (cutoff + 1e-9) * (cutoff + 1e-9);
    let mut shift_work: u128 = 0;
    let mut i = 0usize;
    'pairs: while i < n {
        sampled_atoms += 1;
        let pi = cart[i];
        for j in 0..n {
            let pj = cart[j];
            if !periodic {
                if i == j {
                    continue;
                }
                let dist = (pj - pi).length();
                if dist < r_min || dist >= r_max {
                    continue;
                }
                first_peak_min = first_peak_min.min(dist);
                let b = ((dist - r_min) / dr) as i64;
                if b >= 0 && (b as usize) < bins {
                    hist[b as usize] += 1.0;
                }
                continue;
            }
            // Inline lattice-shift enumeration: identical shift set and
            // distances to `Cell::enumerate_shifts`, without the per-pair
            // vector allocation and distance sort that the RDF does not need.
            let delta = pj - pi;
            let fd = to_frac * delta;
            let (lo, hi) = rdf_shift_bounds(&recip_len_raw, fd, cutoff);
            for iz in lo[2]..=hi[2] {
                let base_z = cv * iz as f64;
                for iy in lo[1]..=hi[1] {
                    let base_yz = base_z + bv * iy as f64;
                    for ix in lo[0]..=hi[0] {
                        if i == j && ix == 0 && iy == 0 && iz == 0 {
                            continue;
                        }
                        shift_work += 1;
                        if shift_work > RDF_SHIFT_BUDGET {
                            break 'pairs;
                        }
                        let d = delta + av * ix as f64 + base_yz;
                        let d2 = d.length_sq();
                        if d2 > limit_sq {
                            continue;
                        }
                        let dist = d2.sqrt();
                        if dist < r_min || dist >= r_max {
                            continue;
                        }
                        first_peak_min = first_peak_min.min(dist);
                        let b = ((dist - r_min) / dr) as i64;
                        if b >= 0 && (b as usize) < bins {
                            hist[b as usize] += 1.0;
                        }
                    }
                }
            }
        }
        i = i.saturating_add(stride);
    }
    if sampled_atoms == 0 {
        return out;
    }

    let density = if periodic {
        n as f64 / cell.volume
    } else {
        let radius = structure.bound_radius;
        n as f64 / (1.0f64).max((4.0 / 3.0) * PI * radius * radius * radius)
    };
    let mut raw_g = vec![0.0f64; bins];
    for i in 0..bins {
        let ri = out.r[i] as f64;
        let shell_vol = 4.0 * PI * ri * ri * dr;
        let expected = sampled_atoms as f64 * shell_vol * density.max(1e-6);
        raw_g[i] = if expected > 0.0 {
            hist[i] / expected
        } else {
            0.0
        };
    }

    // Smooth with a narrow Gaussian kernel so sharp crystal shells read cleanly.
    let sigma_bins = (sigma / dr).max(0.4);
    let k_rad = ((sigma_bins * 3.0).ceil() as i64).max(1);
    let mut max_g = 0.0f64;
    for i in 0..bins {
        let mut sum = 0.0f64;
        let mut w_sum = 0.0f64;
        for k in -k_rad..=k_rad {
            let idx = i as i64 + k;
            if idx < 0 || idx >= bins as i64 {
                continue;
            }
            let ratio = k as f64 / sigma_bins;
            let w = (-0.5 * ratio * ratio).exp();
            sum += raw_g[idx as usize] * w;
            w_sum += w;
        }
        let value = if w_sum > 0.0 { sum / w_sum } else { raw_g[i] };
        out.g[i] = value as f32;
        max_g = max_g.max(value);
    }
    out.max_g = max_g.max(1.0) as f32;
    out.first_peak_r = if first_peak_min < 1e8 {
        first_peak_min as f32
    } else {
        0.0
    };
    out
}

// ------------------------------------------------------------------ lattice planes
#[derive(Clone, Debug)]
pub struct LatticePlaneSpec {
    pub h: i32,
    pub k: i32,
    pub l: i32,
    pub offset: f32,
    pub color: Color,
    pub visible: bool,
}

impl Default for LatticePlaneSpec {
    fn default() -> Self {
        Self {
            h: 1,
            k: 0,
            l: 0,
            offset: 0.5,
            color: Color::new(0.24, 0.72, 0.86, 0.34),
            visible: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct LatticePlaneMesh {
    pub polygon: Vec<Vec3>,
    pub normal: Vec3,
    pub d_spacing: f64,
    pub color: Color,
}

/// Interplanar spacing `d_hkl` in Angstrom.
pub fn interplanar_spacing(cell: &Cell, h: i32, k: i32, l: i32) -> f64 {
    if !cell.valid || (h == 0 && k == 0 && l == 0) {
        return 0.0;
    }
    let g = cell.reciprocal_vector(0) * h as f64
        + cell.reciprocal_vector(1) * k as f64
        + cell.reciprocal_vector(2) * l as f64;
    let len = g.length();
    if len > 1e-12 {
        1.0 / len
    } else {
        0.0
    }
}

/// Angle between the normals of two lattice planes in degrees.
pub fn interplanar_angle_degrees(
    cell: &Cell,
    h1: i32,
    k1: i32,
    l1: i32,
    h2: i32,
    k2: i32,
    l2: i32,
) -> f64 {
    if !cell.valid {
        return 0.0;
    }
    let g1 = cell.reciprocal_vector(0) * h1 as f64
        + cell.reciprocal_vector(1) * k1 as f64
        + cell.reciprocal_vector(2) * l1 as f64;
    let g2 = cell.reciprocal_vector(0) * h2 as f64
        + cell.reciprocal_vector(1) * k2 as f64
        + cell.reciprocal_vector(2) * l2 as f64;
    let l1v = g1.length();
    let l2v = g2.length();
    if l1v < 1e-12 || l2v < 1e-12 {
        return 0.0;
    }
    let cos_a = clamp_f64(g1.dot(g2) / (l1v * l2v), -1.0, 1.0);
    cos_a.acos() * RAD_TO_DEG
}

/// Unit normal of the `(h k l)` plane in world space.
pub fn plane_normal_world(cell: &Cell, h: i32, k: i32, l: i32) -> Vec3 {
    if !cell.valid || (h == 0 && k == 0 && l == 0) {
        return Vec3::new(0.0, 1.0, 0.0);
    }
    let g = cell.reciprocal_vector(0) * h as f64
        + cell.reciprocal_vector(1) * k as f64
        + cell.reciprocal_vector(2) * l as f64;
    let len = g.length();
    if len < 1e-12 {
        return Vec3::new(0.0, 1.0, 0.0);
    }
    Vec3::new((g.x / len) as f32, (g.y / len) as f32, (g.z / len) as f32)
}

/// Unit vector of the crystallographic direction `[u v w]` in world space.
pub fn direction_world(cell: &Cell, u: i32, v: i32, w: i32) -> Vec3 {
    if !cell.valid || (u == 0 && v == 0 && w == 0) {
        return Vec3::new(1.0, 0.0, 0.0);
    }
    let d = cell.av * u as f64 + cell.bv * v as f64 + cell.cv * w as f64;
    let len = d.length();
    if len < 1e-12 {
        return Vec3::new(1.0, 0.0, 0.0);
    }
    Vec3::new((d.x / len) as f32, (d.y / len) as f32, (d.z / len) as f32)
}

/// Clips `h*x + k*y + l*z = offset` against the supercell block and returns the
/// convex polygon in the renderer's block-centred world frame.
pub fn build_lattice_plane_mesh(
    cell: &Cell,
    supercell: IVec3,
    spec: &LatticePlaneSpec,
) -> Option<LatticePlaneMesh> {
    if !cell.valid || (spec.h == 0 && spec.k == 0 && spec.l == 0) {
        return None;
    }
    let nx = supercell.x.max(1) as f64;
    let ny = supercell.y.max(1) as f64;
    let nz = supercell.z.max(1) as f64;
    // Finite offsets only; NaN repeats the reference's no-intersection result.
    if !spec.offset.is_finite() {
        return None;
    }
    let h = spec.h as f64;
    let k = spec.k as f64;
    let l = spec.l as f64;
    let rhs = spec.offset as f64;

    let corners = [
        DVec3::new(0.0, 0.0, 0.0),
        DVec3::new(nx, 0.0, 0.0),
        DVec3::new(0.0, ny, 0.0),
        DVec3::new(nx, ny, 0.0),
        DVec3::new(0.0, 0.0, nz),
        DVec3::new(nx, 0.0, nz),
        DVec3::new(0.0, ny, nz),
        DVec3::new(nx, ny, nz),
    ];
    let edges: [(usize, usize); 12] = [
        (0, 1),
        (2, 3),
        (4, 5),
        (6, 7),
        (0, 2),
        (1, 3),
        (4, 6),
        (5, 7),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    let eval = |f: &DVec3| h * f.x + k * f.y + l * f.z - rhs;
    let mut frac_pts: Vec<DVec3> = Vec::new();
    let eps = 1e-7;
    let push_unique = |p: DVec3, frac_pts: &mut Vec<DVec3>| {
        for q in frac_pts.iter() {
            if (p - *q).length_sq() < 1e-10 {
                return;
            }
        }
        frac_pts.push(p);
    };
    for &(ia, ib) in &edges {
        let a = corners[ia];
        let b = corners[ib];
        let va = eval(&a);
        let vb = eval(&b);
        if va.abs() <= eps && vb.abs() <= eps {
            push_unique(a, &mut frac_pts);
            push_unique(b, &mut frac_pts);
        } else if va.abs() <= eps {
            push_unique(a, &mut frac_pts);
        } else if vb.abs() <= eps {
            push_unique(b, &mut frac_pts);
        } else if (va < 0.0 && vb > 0.0) || (va > 0.0 && vb < 0.0) {
            let t = va / (va - vb);
            push_unique(a + (b - a) * t, &mut frac_pts);
        }
    }
    if frac_pts.len() < 3 {
        return None;
    }

    let block_center = cell.to_cart(DVec3::new(nx * 0.5, ny * 0.5, nz * 0.5));
    let mut world_pts: Vec<Vec3> = Vec::with_capacity(frac_pts.len());
    let mut centroid = Vec3::ZERO;
    for f in &frac_pts {
        let w = cell.to_cart(*f) - block_center;
        let wf = Vec3::new(w.x as f32, w.y as f32, w.z as f32);
        world_pts.push(wf);
        centroid += wf;
    }
    centroid = centroid / (world_pts.len() as f32);

    let normal = plane_normal_world(cell, spec.h, spec.k, spec.l);
    let reference = if normal.x.abs() < 0.8 {
        Vec3::new(1.0, 0.0, 0.0)
    } else {
        Vec3::new(0.0, 1.0, 0.0)
    };
    let u = normal.cross(reference).normalized();
    let v = normal.cross(u);
    world_pts.sort_by(|a, b| {
        let da = *a - centroid;
        let db = *b - centroid;
        let angle_a = da.dot(v).atan2(da.dot(u));
        let angle_b = db.dot(v).atan2(db.dot(u));
        angle_a
            .partial_cmp(&angle_b)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    Some(LatticePlaneMesh {
        polygon: world_pts,
        normal,
        d_spacing: interplanar_spacing(cell, spec.h, spec.k, spec.l),
        color: spec.color,
    })
}

/// World-space plane equation `(nx, ny, nz, d)` with `dot(n, P) = d` in the
/// block-centred world frame.
pub fn lattice_plane_world_equation(
    cell: &Cell,
    supercell: IVec3,
    h: i32,
    k: i32,
    l: i32,
    offset: f32,
) -> [f32; 4] {
    if !cell.valid || (h == 0 && k == 0 && l == 0) {
        return [0.0, 1.0, 0.0, 0.0];
    }
    let g = cell.reciprocal_vector(0) * h as f64
        + cell.reciprocal_vector(1) * k as f64
        + cell.reciprocal_vector(2) * l as f64;
    let g_len = g.length();
    if g_len < 1e-12 || !g_len.is_finite() {
        return [0.0, 1.0, 0.0, 0.0];
    }
    let n = g / g_len;
    let center_dot = 0.5
        * (h as f64 * supercell.x.max(1) as f64
            + k as f64 * supercell.y.max(1) as f64
            + l as f64 * supercell.z.max(1) as f64);
    let d_world = (offset as f64 - center_dot) / g_len;
    [n.x as f32, n.y as f32, n.z as f32, d_world as f32]
}

// ------------------------------------------------------------------ metrics
#[derive(Clone, Debug)]
pub struct CrystalMetrics {
    pub system_en: &'static str,
    pub system_zh: &'static str,
    pub density_gcm3: f64,
    pub packing_fraction: f64,
    pub void_fraction: f64,
    pub molar_mass: f64,
}

impl Default for CrystalMetrics {
    fn default() -> Self {
        Self {
            system_en: "Unknown",
            system_zh: "未知",
            density_gcm3: 0.0,
            packing_fraction: 0.0,
            void_fraction: 0.0,
            molar_mass: 0.0,
        }
    }
}

/// Crystal system, density (g/cm^3), packing fraction and cell mass.
pub fn compute_crystal_metrics(structure: &Structure) -> CrystalMetrics {
    let mut m = CrystalMetrics::default();
    if structure.space_group_number > 0 {
        let sg = structure.space_group_number;
        let (en, zh) = if sg <= 2 {
            ("Triclinic", "三斜晶系")
        } else if sg <= 15 {
            ("Monoclinic", "单斜晶系")
        } else if sg <= 74 {
            ("Orthorhombic", "正交晶系")
        } else if sg <= 142 {
            ("Tetragonal", "四方晶系")
        } else if sg <= 167 {
            ("Trigonal", "三方晶系")
        } else if sg <= 194 {
            ("Hexagonal", "六方晶系")
        } else {
            ("Cubic", "立方晶系")
        };
        m.system_en = en;
        m.system_zh = zh;
    } else if structure.cell.valid {
        let c = &structure.cell;
        let near = |x: f64, y: f64, tol: f64| (x - y).abs() <= tol;
        let ab = near(c.a, c.b, 1e-2 * c.a.max(c.b));
        let bc = near(c.b, c.c, 1e-2 * c.b.max(c.c));
        let a90 = near(c.alpha, 90.0, 0.25);
        let b90 = near(c.beta, 90.0, 0.25);
        let g90 = near(c.gamma, 90.0, 0.25);
        let g120 = near(c.gamma, 120.0, 0.25);
        let (en, zh) = if a90 && b90 && g90 {
            if ab && bc {
                ("Cubic", "立方晶系")
            } else if ab || bc || near(c.a, c.c, 1e-2 * c.a.max(c.c)) {
                ("Tetragonal", "四方晶系")
            } else {
                ("Orthorhombic", "正交晶系")
            }
        } else if a90 && b90 && g120 && ab {
            ("Hexagonal", "六方晶系")
        } else if (a90 && g90) || (a90 && b90) || (b90 && g90) {
            ("Monoclinic", "单斜晶系")
        } else {
            ("Triclinic", "三斜晶系")
        };
        m.system_en = en;
        m.system_zh = zh;
    }

    let mut mass = 0.0f64;
    let mut atom_vol = 0.0f64;
    let four_thirds_pi = (4.0 / 3.0) * PI;
    for atom in &structure.atoms {
        if atom.z <= 0 {
            continue;
        }
        let info = get_element(atom.z);
        let occ = clamp_f64(atom.occupancy as f64, 0.0, 1.0);
        mass += info.atomic_mass * occ;
        let r = if info.covalent_radius > 0.1 {
            info.covalent_radius
        } else {
            0.77
        };
        atom_vol += four_thirds_pi * r * r * r * occ;
    }
    m.molar_mass = mass;
    if structure.cell.valid && structure.cell.volume > 1e-6 {
        m.density_gcm3 = mass * 1.66053907 / structure.cell.volume;
        m.packing_fraction = clamp_f64(atom_vol / structure.cell.volume, 0.0, 1.0);
        m.void_fraction = clamp_f64(1.0 - m.packing_fraction, 0.0, 1.0);
    }
    m
}

/// Signed IUPAC dihedral/torsion angle (A-B-C-D) in degrees in [-180, 180].
pub fn compute_dihedral_degrees(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> f32 {
    let b0 = a - b;
    let b1 = c - b;
    let b2 = d - c;
    let b1_len = b1.length();
    if b1_len < 1e-6 {
        return 0.0;
    }
    let b1n = b1 / b1_len;
    // Project b0 and b2 onto the plane perpendicular to b1.
    let v = b0 - b1n * b0.dot(b1n);
    let w = b2 - b1n * b2.dot(b1n);
    let x = v.dot(w);
    let y = b1n.cross(v).dot(w);
    y.atan2(x).to_degrees()
}

#[derive(Clone, Debug)]
pub struct ReciprocalCellMetrics {
    pub valid: bool,
    pub a_star: f64,
    pub b_star: f64,
    pub c_star: f64,
    pub alpha_star: f64,
    pub beta_star: f64,
    pub gamma_star: f64,
    pub volume_star: f64,
}

impl Default for ReciprocalCellMetrics {
    fn default() -> Self {
        Self {
            valid: false,
            a_star: 0.0,
            b_star: 0.0,
            c_star: 0.0,
            alpha_star: 90.0,
            beta_star: 90.0,
            gamma_star: 90.0,
            volume_star: 0.0,
        }
    }
}

/// Reciprocal-cell edge lengths, angles and volume.
pub fn compute_reciprocal_metrics(cell: &Cell) -> ReciprocalCellMetrics {
    let mut out = ReciprocalCellMetrics::default();
    if !cell.valid || cell.volume <= 1e-9 {
        return out;
    }
    let a_s = cell.reciprocal_vector(0);
    let b_s = cell.reciprocal_vector(1);
    let c_s = cell.reciprocal_vector(2);
    out.a_star = a_s.length();
    out.b_star = b_s.length();
    out.c_star = c_s.length();
    if out.a_star <= 1e-12 || out.b_star <= 1e-12 || out.c_star <= 1e-12 {
        return out;
    }
    let angle_deg = |u: DVec3, v: DVec3, lu: f64, lv: f64| -> f64 {
        clamp_f64(u.dot(v) / (lu * lv), -1.0, 1.0).acos() * RAD_TO_DEG
    };
    out.alpha_star = angle_deg(b_s, c_s, out.b_star, out.c_star);
    out.beta_star = angle_deg(a_s, c_s, out.a_star, out.c_star);
    out.gamma_star = angle_deg(a_s, b_s, out.a_star, out.b_star);
    out.volume_star = 1.0 / cell.volume;
    out.valid = true;
    out
}

// ------------------------------------------------------------------ SAED
#[derive(Clone, Debug)]
pub struct SaedParams {
    pub zone_axis: IVec3,
    pub max_inv_d: f64,
    pub min_relative_intensity: f64,
    pub default_biso: f64,
    pub max_index: i32,
}

impl Default for SaedParams {
    fn default() -> Self {
        Self {
            zone_axis: IVec3::new(0, 0, 1),
            max_inv_d: 1.60,
            min_relative_intensity: 0.2,
            default_biso: 0.50,
            max_index: 16,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SaedSpot {
    pub h: i32,
    pub k: i32,
    pub l: i32,
    pub gx: f32,
    pub gy: f32,
    pub d_spacing: f64,
    pub rel_intensity: f64,
    pub transmitted: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SaedPattern {
    pub zone_axis: IVec3,
    pub max_inv_d: f64,
    pub x_axis_label: String,
    pub y_axis_label: String,
    pub spots: Vec<SaedSpot>,
}

/// Mott-Bethe kinematic electron scattering factor (up to constant scale):
/// `f_e(s) = 0.023934 * (Z - f_X(s)) / s^2`, `s = sin(theta)/lambda`.
fn electron_form_factor(z: i32, s: f64) -> f64 {
    if z <= 0 {
        return 0.0;
    }
    let s_safe = s.max(0.02);
    let fx = atomic_form_factor(z, s_safe);
    let diff = (z as f64 - fx).max(0.0);
    0.023934 * diff / (s_safe * s_safe)
}

fn format_hkl(h: i32, k: i32, l: i32) -> String {
    format!("({} {} {})", h, k, l)
}

/// Simulates a kinematic SAED pattern along the given zone axis.
pub fn compute_saed_pattern(structure: &Structure, params: &SaedParams) -> SaedPattern {
    let mut out = SaedPattern::default();
    out.zone_axis = params.zone_axis;
    if out.zone_axis.x == 0 && out.zone_axis.y == 0 && out.zone_axis.z == 0 {
        out.zone_axis = IVec3::new(0, 0, 1);
    }
    let g_max = clamp_param(params.max_inv_d, 0.3, 4.0);
    out.max_inv_d = g_max;

    if !structure.cell.valid || structure.atoms.is_empty() || !structure.periodic {
        return out;
    }
    let cell = &structure.cell;
    let a_star = cell.reciprocal_vector(0);
    let b_star = cell.reciprocal_vector(1);
    let c_star = cell.reciprocal_vector(2);

    let u = out.zone_axis.x;
    let v = out.zone_axis.y;
    let w = out.zone_axis.z;
    let beam = (cell.av * u as f64 + cell.bv * v as f64 + cell.cv * w as f64).normalized();
    if beam.length_sq() < 1e-12 {
        return out;
    }

    // Zone-law reciprocal vectors (h*u + k*v + l*w == 0) within gMax. The index
    // bound is clamped so adversarial parameters cannot explode the search.
    let max_index = params.max_index.clamp(1, SAED_MAX_INDEX);
    let h_max = clamp_f64((cell.a * g_max).floor() + 1.0, 1.0, max_index as f64) as i32;
    let k_max = clamp_f64((cell.b * g_max).floor() + 1.0, 1.0, max_index as f64) as i32;
    let l_max = clamp_f64((cell.c * g_max).floor() + 1.0, 1.0, max_index as f64) as i32;

    struct Candidate {
        h: i32,
        k: i32,
        l: i32,
        g: DVec3,
        g2: f64,
    }
    let mut cands: Vec<Candidate> = Vec::new();
    let g_max_sq = g_max * g_max;
    for h in -h_max..=h_max {
        let gh = a_star * h as f64;
        for k in -k_max..=k_max {
            let ghk = gh + b_star * k as f64;
            for l in -l_max..=l_max {
                if h == 0 && k == 0 && l == 0 {
                    continue;
                }
                if (h as i64) * (u as i64) + (k as i64) * (v as i64) + (l as i64) * (w as i64) != 0
                {
                    continue;
                }
                let g = ghk + c_star * l as f64;
                let g2 = g.length_sq();
                if g2 > g_max_sq || g2 < 1e-10 {
                    continue;
                }
                cands.push(Candidate { h, k, l, g, g2 });
            }
        }
    }

    // Always include the transmitted central beam (000).
    out.spots.push(SaedSpot {
        h: 0,
        k: 0,
        l: 0,
        gx: 0.0,
        gy: 0.0,
        d_spacing: 0.0,
        rel_intensity: 100.0,
        transmitted: true,
    });
    if cands.is_empty() {
        return out;
    }

    let candidate_less = |a: &Candidate, b: &Candidate| -> std::cmp::Ordering {
        if (a.g2 - b.g2).abs() > 1e-6 {
            return a.g2.partial_cmp(&b.g2).unwrap_or(std::cmp::Ordering::Equal);
        }
        let pa = (if a.h > 0 { 4 } else { 0 })
            + (if a.k > 0 { 2 } else { 0 })
            + (if a.l > 0 { 1 } else { 0 });
        let pb = (if b.h > 0 { 4 } else { 0 })
            + (if b.k > 0 { 2 } else { 0 })
            + (if b.l > 0 { 1 } else { 0 });
        pb.cmp(&pa)
    };
    cands.sort_by(candidate_less);

    let primary = &cands[0];
    let e1 = (primary.g - beam * primary.g.dot(beam)).normalized();
    let e2 = beam.cross(e1).normalized();
    out.x_axis_label = format_hkl(primary.h, primary.k, primary.l);
    let mut best_y_score = -1.0f64;
    for c in &cands {
        let gn = c.g / c.g2.sqrt();
        let align_y = gn.dot(e2);
        if align_y > 0.55 {
            let score = align_y / c.g2.sqrt();
            if score > best_y_score {
                best_y_score = score;
                out.y_axis_label = format_hkl(c.h, c.k, c.l);
            }
        }
    }

    struct Species {
        z: i32,
        x: Vec<f64>,
        y: Vec<f64>,
        zc: Vec<f64>,
        occ: Vec<f64>,
        biso: Vec<f64>,
    }
    let default_biso = if params.default_biso.is_finite() {
        clamp_f64(params.default_biso, 0.0, 20.0)
    } else {
        0.5
    };
    let mut species: Vec<Species> = Vec::new();
    for atom in &structure.atoms {
        if atom.z <= 0 || !(atom.occupancy > 0.0) {
            continue;
        }
        let biso = biso_for_atom(structure, atom, default_biso);
        let index = match species.iter().position(|s| s.z == atom.z) {
            Some(index) => index,
            None => {
                species.push(Species {
                    z: atom.z,
                    x: Vec::new(),
                    y: Vec::new(),
                    zc: Vec::new(),
                    occ: Vec::new(),
                    biso: Vec::new(),
                });
                species.len() - 1
            }
        };
        let sp = &mut species[index];
        sp.x.push(atom.frac.x);
        sp.y.push(atom.frac.y);
        sp.zc.push(atom.frac.z);
        sp.occ.push(atom.occupancy as f64);
        sp.biso.push(biso);
    }

    struct RawSpot {
        h: i32,
        k: i32,
        l: i32,
        gx: f32,
        gy: f32,
        d_spacing: f64,
        raw_i: f64,
    }
    // Audit IN-03: bound the total scatterer work (candidates x atoms).
    let scatterers: usize = species.iter().map(|s| s.x.len()).sum();
    let candidate_budget = (SAED_WORK_BUDGET / (scatterers.max(1) as u128)).max(1) as usize;
    let mut raw: Vec<RawSpot> = Vec::with_capacity(cands.len().min(candidate_budget));
    let mut max_i = 0.0f64;
    let two_pi = 2.0 * PI;
    for c in cands.iter().take(candidate_budget) {
        let inv_d = c.g2.sqrt();
        let s = 0.5 * inv_d;
        let s2 = s * s;
        let mut re = 0.0f64;
        let mut im = 0.0f64;
        let hf = c.h as f64;
        let kf = c.k as f64;
        let lf = c.l as f64;
        for sp in &species {
            let fe = electron_form_factor(sp.z, s);
            if fe <= 1e-9 {
                continue;
            }
            let mut gre = 0.0f64;
            let mut gim = 0.0f64;
            for i in 0..sp.x.len() {
                let w = sp.occ[i] * (-sp.biso[i] * s2).exp();
                let phase = two_pi * (hf * sp.x[i] + kf * sp.y[i] + lf * sp.zc[i]);
                gre += w * phase.cos();
                gim += w * phase.sin();
            }
            re += fe * gre;
            im += fe * gim;
        }
        let f2 = re * re + im * im;
        if f2 < 1e-8 {
            continue;
        }
        max_i = max_i.max(f2);
        raw.push(RawSpot {
            h: c.h,
            k: c.k,
            l: c.l,
            gx: c.g.dot(e1) as f32,
            gy: c.g.dot(e2) as f32,
            d_spacing: 1.0 / inv_d,
            raw_i: f2,
        });
    }
    if max_i > 1e-12 {
        let scale = 100.0 / max_i;
        for r in &raw {
            let rel = r.raw_i * scale;
            if rel < params.min_relative_intensity {
                continue;
            }
            out.spots.push(SaedSpot {
                h: r.h,
                k: r.k,
                l: r.l,
                gx: r.gx,
                gy: r.gy,
                d_spacing: r.d_spacing,
                rel_intensity: rel,
                transmitted: false,
            });
        }
    }
    out
}

// ------------------------------------------------------------------ polyhedra
#[derive(Clone, Debug)]
pub struct PolyhedronMetrics {
    pub site_index: i32,
    pub center_z: i32,
    pub site_label: String,
    pub multiplicity: usize,
    pub coordination_number: usize,
    pub mean_bond_length: f64,
    pub min_bond_length: f64,
    pub max_bond_length: f64,
    pub distortion_index: f64,
    pub econ: f64,
    pub volume: f64,
    pub angle_variance: f64,
    pub shape_en: &'static str,
    pub shape_zh: &'static str,
}

impl Default for PolyhedronMetrics {
    fn default() -> Self {
        Self {
            site_index: -1,
            center_z: 0,
            site_label: String::new(),
            multiplicity: 1,
            coordination_number: 0,
            mean_bond_length: 0.0,
            min_bond_length: 0.0,
            max_bond_length: 0.0,
            distortion_index: 0.0,
            econ: 0.0,
            volume: 0.0,
            angle_variance: 0.0,
            shape_en: "Other",
            shape_zh: "其他",
        }
    }
}

/// Exact convex hull volume for small coordination shells (n <= 24) by
/// enumerating hull faces through all vertex triples.
fn compute_convex_hull_volume(verts: &[DVec3]) -> f64 {
    let n = verts.len();
    if n < 4 {
        return 0.0;
    }
    let mut centroid = DVec3::ZERO;
    for v in verts {
        centroid += *v;
    }
    centroid = centroid / n as f64;

    let cap = n.min(24);
    let mut volume = 0.0f64;
    const EPS: f64 = 1e-5;

    for i in 0..cap {
        for j in (i + 1)..cap {
            for k in (j + 1)..cap {
                let mut normal = (verts[j] - verts[i]).cross(verts[k] - verts[i]);
                let n_len = normal.length();
                if n_len < 1e-8 {
                    continue;
                }
                normal = normal / n_len;
                if normal.dot(verts[i] - centroid) < 0.0 {
                    normal = -normal;
                }
                let d0 = normal.dot(verts[i]);
                let mut is_face = true;
                let mut coplanar_earlier = false;
                for m in 0..cap {
                    if m == i || m == j || m == k {
                        continue;
                    }
                    let side = normal.dot(verts[m]) - d0;
                    if side > EPS {
                        is_face = false;
                        break;
                    }
                    if side >= -EPS && m < i {
                        // Coplanar polygon: only process from its lowest-index vertex i.
                        coplanar_earlier = true;
                        break;
                    }
                }
                if !is_face || coplanar_earlier {
                    continue;
                }

                let mut face_idx: Vec<usize> = Vec::new();
                for m in 0..cap {
                    let side = normal.dot(verts[m]) - d0;
                    if side.abs() <= EPS {
                        face_idx.push(m);
                    }
                }
                if face_idx.len() < 3 {
                    continue;
                }
                // Deduplicate coplanar faces (>3 verts): require (j, k) to be
                // the smallest two after i.
                if face_idx.len() > 3 {
                    face_idx.sort_unstable();
                    if face_idx[0] != i || face_idx[1] != j || face_idx[2] != k {
                        continue;
                    }
                }

                let mut f_center = DVec3::ZERO;
                for &idx in &face_idx {
                    f_center += verts[idx];
                }
                f_center = f_center / face_idx.len() as f64;
                let reference = if normal.x.abs() < 0.8 {
                    DVec3::X
                } else {
                    DVec3::Y
                };
                let u = normal.cross(reference).normalized();
                let v = normal.cross(u);
                face_idx.sort_by(|&a, &b| {
                    let da = verts[a] - f_center;
                    let db = verts[b] - f_center;
                    let aa = da.dot(v).atan2(da.dot(u));
                    let ab = db.dot(v).atan2(db.dot(u));
                    aa.partial_cmp(&ab).unwrap_or(std::cmp::Ordering::Equal)
                });

                let v0 = verts[face_idx[0]];
                for t in 1..face_idx.len() - 1 {
                    let v1 = verts[face_idx[t]];
                    let v2 = verts[face_idx[t + 1]];
                    volume += (v0 - centroid)
                        .dot((v1 - centroid).cross(v2 - centroid))
                        .abs()
                        / 6.0;
                }
            }
        }
    }
    volume
}

/// Classifies a coordination geometry and returns its angle variance.
fn classify_coordination_geometry(cn: usize, dirs: &[DVec3]) -> (&'static str, &'static str, f64) {
    let mut angle_var = 0.0f64;
    let mut angles: Vec<f64> = Vec::new();
    // Angle statistics are only meaningful for the first shell; cap the count
    // so an atom with an adversarial coordination degree cannot blow up O(n^2).
    let n = dirs.len().min(MAX_CLASSIFY_DIRECTIONS);
    for i in 0..n {
        for j in (i + 1)..n {
            angles.push(dirs[i].dot(dirs[j]).clamp(-1.0, 1.0).acos() * RAD_TO_DEG);
        }
    }
    let max_angle = angles.iter().cloned().fold(0.0f64, f64::max);

    let (en, zh): (&'static str, &'static str) = if cn == 2 {
        if max_angle > 155.0 {
            ("Linear", "直线型")
        } else {
            ("Bent", "弯折型")
        }
    } else if cn == 3 {
        let sum_angles: f64 = angles.iter().sum();
        if sum_angles > 350.0 {
            ("Trigonal planar", "平面三角")
        } else {
            ("Trigonal pyramidal", "三角锥")
        }
    } else if cn == 4 {
        if max_angle > 152.0 {
            let mut var = 0.0f64;
            let mut count = 0usize;
            for &a in &angles {
                if a < 135.0 {
                    var += (a - 90.0) * (a - 90.0);
                    count += 1;
                }
            }
            angle_var = if count > 0 { var / count as f64 } else { 0.0 };
            ("Square planar", "平面正方")
        } else {
            let mut var = 0.0f64;
            for &a in &angles {
                var += (a - 109.47122) * (a - 109.47122);
            }
            angle_var = if angles.len() > 1 {
                var / (angles.len() - 1) as f64
            } else {
                0.0
            };
            ("Tetrahedral", "四面体")
        }
    } else if cn == 5 {
        if max_angle > 165.0 {
            ("Trigonal bipyramidal", "三角双锥")
        } else {
            ("Square pyramidal", "四方锥")
        }
    } else if cn == 6 {
        let mut trans_count = 0usize;
        let mut var = 0.0f64;
        let mut cis_count = 0usize;
        for &a in &angles {
            if a > 145.0 {
                trans_count += 1;
            } else {
                var += (a - 90.0) * (a - 90.0);
                cis_count += 1;
            }
        }
        angle_var = if cis_count > 1 {
            var / (cis_count - 1) as f64
        } else {
            0.0
        };
        if trans_count >= 2 {
            ("Octahedral", "八面体")
        } else {
            ("Trigonal prismatic", "三棱柱")
        }
    } else if cn == 7 {
        ("7-coordinate", "七配位")
    } else if cn == 8 {
        ("Cubic / Antiprismatic", "八配位多面体")
    } else if cn == 12 {
        ("Cuboctahedral", "立方八面体")
    } else {
        ("Polyhedral", "配位多面体")
    };
    (en, zh, angle_var)
}

/// Evaluates coordination geometry, Baur distortion index, Hoppe ECoN and
/// polyhedral volume for unique sites matching `center_zs` (or all bonded
/// sites when `center_zs` is empty).
pub fn analyze_polyhedra(structure: &Structure, center_zs: &[i32]) -> Vec<PolyhedronMetrics> {
    let mut out: Vec<PolyhedronMetrics> = Vec::new();
    if structure.atoms.is_empty() || structure.bonds.is_empty() {
        return out;
    }
    let periodic = structure.cell.valid && structure.periodic;
    let cell = &structure.cell;
    let n_atoms = structure.atoms.len();

    struct Neigh {
        offset: DVec3,
        length: f64,
    }
    let mut adj: Vec<Vec<Neigh>> = (0..n_atoms).map(|_| Vec::new()).collect();
    for b in &structure.bonds {
        if b.a >= n_atoms || b.b >= n_atoms {
            continue;
        }
        if b.flags & bond_flags::HYDROGEN != 0 {
            continue;
        }
        let pa = if periodic {
            cell.to_cart(structure.atoms[b.a].frac)
        } else {
            structure.atoms[b.a].cart
        };
        let pb = if periodic {
            cell.to_cart(structure.atoms[b.b].frac)
        } else {
            structure.atoms[b.b].cart
        };
        let shift_cart = if periodic {
            cell.av * b.shift.x as f64 + cell.bv * b.shift.y as f64 + cell.cv * b.shift.z as f64
        } else {
            DVec3::ZERO
        };
        let d_ab = (pb + shift_cart) - pa;
        let len = d_ab.length();
        if len < 1e-4 {
            continue;
        }
        adj[b.a].push(Neigh {
            offset: d_ab,
            length: len,
        });
        if b.a != b.b || b.shift != IVec3::ZERO {
            adj[b.b].push(Neigh {
                offset: -d_ab,
                length: len,
            });
        }
    }

    let want_z = |z: i32| -> bool { center_zs.is_empty() || center_zs.contains(&z) };

    // Group by asymmetric site index so equivalent sites summarize cleanly.
    let mut by_site: BTreeMap<i32, Vec<usize>> = BTreeMap::new();
    for i in 0..n_atoms {
        let atom = &structure.atoms[i];
        if !want_z(atom.z) {
            continue;
        }
        if adj[i].len() < 2 {
            continue;
        }
        let key = if atom.site < structure.sites.len() {
            atom.site as i32
        } else {
            -1000 - atom.z
        };
        by_site.entry(key).or_default().push(i);
    }

    for (key, indices) in &by_site {
        if indices.is_empty() {
            continue;
        }
        let rep_idx = indices[0];
        let rep = &structure.atoms[rep_idx];
        let neighs = &adj[rep_idx];
        let cn = neighs.len();

        let mut m = PolyhedronMetrics::default();
        m.site_index = if *key >= 0 { *key } else { -1 };
        m.center_z = rep.z;
        m.site_label = if *key >= 0
            && (*key as usize) < structure.sites.len()
            && !structure.sites[*key as usize].label.is_empty()
        {
            structure.sites[*key as usize].label.clone()
        } else {
            element_symbol(rep.z).to_string()
        };
        m.multiplicity = indices.len();
        m.coordination_number = cn;

        let mut sum_l = 0.0f64;
        let mut min_l = 1e9f64;
        let mut max_l = 0.0f64;
        let mut verts: Vec<DVec3> = Vec::with_capacity(cn);
        let mut dirs: Vec<DVec3> = Vec::with_capacity(cn);
        for nb in neighs {
            sum_l += nb.length;
            min_l = min_l.min(nb.length);
            max_l = max_l.max(nb.length);
            verts.push(nb.offset);
            dirs.push(nb.offset / nb.length);
        }
        m.mean_bond_length = sum_l / cn as f64;
        m.min_bond_length = min_l;
        m.max_bond_length = max_l;

        // Baur distortion index D = (1/n) * sum(|l_i - l_avg| / l_avg).
        let mut dev_sum = 0.0f64;
        for nb in neighs {
            dev_sum += (nb.length - m.mean_bond_length).abs();
        }
        m.distortion_index = if m.mean_bond_length > 1e-6 {
            dev_sum / (cn as f64 * m.mean_bond_length)
        } else {
            0.0
        };

        // Hoppe iterative Effective Coordination Number (ECoN).
        let mut lav = min_l.max(1e-4);
        for _ in 0..10 {
            let mut num = 0.0f64;
            let mut den = 0.0f64;
            for nb in neighs {
                let r = nb.length / lav;
                let r6 = r * r * r * r * r * r;
                let w = (1.0 - r6).exp();
                num += nb.length * w;
                den += w;
            }
            if den > 1e-12 {
                lav = num / den;
            }
        }
        let mut econ = 0.0f64;
        for nb in neighs {
            let r = nb.length / lav;
            let r6 = r * r * r * r * r * r;
            econ += (1.0 - r6).exp();
        }
        m.econ = econ;

        if cn >= 4 {
            m.volume = compute_convex_hull_volume(&verts);
        }
        let (en, zh, angle_var) = classify_coordination_geometry(cn, &dirs);
        m.shape_en = en;
        m.shape_zh = zh;
        m.angle_variance = angle_var;
        out.push(m);
    }

    out.sort_by(|a, b| {
        if a.coordination_number != b.coordination_number {
            return b.coordination_number.cmp(&a.coordination_number);
        }
        b.center_z.cmp(&a.center_z)
    });
    out
}

#[derive(Clone, Debug, Default)]
pub struct SiteMultiplicityInfo {
    pub site_index: usize,
    pub z: i32,
    pub label: String,
    pub multiplicity: usize,
    pub occupancy: f64,
    pub frac: crate::math::DVec3,
    pub coordination_number: usize,
}

/// Site multiplicities and per-site coordination numbers.
///
/// When the structure has no asymmetric sites the atoms are grouped by
/// element; in that fallback `site_index` is `usize::MAX` (the reference
/// engine uses `-1`).
pub fn compute_site_multiplicities(structure: &Structure) -> Vec<SiteMultiplicityInfo> {
    let mut out: Vec<SiteMultiplicityInfo> = Vec::new();
    let n_sites = structure.sites.len();
    let n_atoms = structure.atoms.len();
    let mut degree = vec![0usize; n_atoms];
    for b in &structure.bonds {
        if b.flags & bond_flags::HYDROGEN != 0 {
            continue;
        }
        if b.a < n_atoms {
            degree[b.a] += 1;
        }
        if b.b < n_atoms && (b.a != b.b || b.shift != IVec3::ZERO) {
            degree[b.b] += 1;
        }
    }

    if n_sites == 0 {
        for &z in &structure.element_order {
            let mut info = SiteMultiplicityInfo {
                site_index: usize::MAX,
                z,
                label: element_symbol(z).to_string(),
                ..Default::default()
            };
            for i in 0..n_atoms {
                if structure.atoms[i].z != z {
                    continue;
                }
                if info.multiplicity == 0 {
                    info.frac = structure.atoms[i].frac;
                    info.occupancy = structure.atoms[i].occupancy as f64;
                    info.coordination_number = degree[i];
                }
                info.multiplicity += 1;
            }
            if info.multiplicity > 0 {
                out.push(info);
            }
        }
        return out;
    }

    out.resize(n_sites, SiteMultiplicityInfo::default());
    for s in 0..n_sites {
        let site = &structure.sites[s];
        out[s].site_index = s;
        out[s].z = site.z;
        out[s].label = if !site.label.is_empty() {
            site.label.clone()
        } else {
            element_symbol(site.z).to_string()
        };
        out[s].occupancy = site.occupancy;
        out[s].frac = site.frac;
    }
    for i in 0..n_atoms {
        let atom = &structure.atoms[i];
        if atom.site < n_sites {
            let entry = &mut out[atom.site];
            if entry.multiplicity == 0 {
                entry.coordination_number = degree[i];
            }
            entry.multiplicity += 1;
        }
    }
    out
}

// ------------------------------------------------------------------ transformations

/// Wraps all periodic atom fractional coordinates into `[0, 1)` and rebuilds
/// the derived data (positions, counts, bonds).
pub fn wrap_atoms_to_unit_cell(structure: &mut Structure) {
    if !structure.periodic || !structure.cell.valid {
        return;
    }
    let cell = structure.cell;
    for atom in &mut structure.atoms {
        atom.frac = cell.wrap_fractional(atom.frac).0;
        atom.cart = cell.to_cart(atom.frac);
    }
    for site in &mut structure.sites {
        site.frac = cell.wrap_fractional(site.frac).0;
        site.cart = cell.to_cart(site.frac);
    }
    refresh_structure(structure);
    rebuild_bond_table(structure, &BondingOptions::default());
}

/// Materializes an editable P1 supercell (`a' = nx*a`, ...). Repetitions are
/// clamped to `1..=8`; non-periodic structures are returned unchanged.
pub fn make_supercell_structure(structure: &Structure, reps: IVec3) -> Structure {
    let mut nx = reps.x.clamp(1, 8);
    let mut ny = reps.y.clamp(1, 8);
    let mut nz = reps.z.clamp(1, 8);
    if !structure.periodic || !structure.cell.valid || (nx == 1 && ny == 1 && nz == 1) {
        return structure.clone();
    }
    // Keep the materialised P1 cell inside the kernel's atom cap; shrink the
    // repetition along c, then b, then a if the request would exceed it.
    let mut capped = false;
    let fits = |nx: i32, ny: i32, nz: i32, atoms: usize| -> bool {
        let reps = (nx as u128) * (ny as u128) * (nz as u128);
        (atoms as u128).saturating_mul(reps) <= MAX_EXPANDED_ATOMS as u128
    };
    while !fits(nx, ny, nz, structure.atoms.len()) && (nx > 1 || ny > 1 || nz > 1) {
        if nz > 1 {
            nz -= 1;
        } else if ny > 1 {
            ny -= 1;
        } else {
            nx -= 1;
        }
        capped = true;
    }
    if nx == 1 && ny == 1 && nz == 1 && capped {
        return structure.clone();
    }
    let mut out = Structure::default();
    out.truncated = capped;
    out.format = structure.format;
    out.title = format!("{} ({}x{}x{} P1)", structure.title, nx, ny, nz);
    out.block_name = structure.block_name.clone();
    out.space_group_name = "P 1".to_string();
    out.space_group_number = 1;
    out.symmetry_op_count = 1;
    out.periodic = true;
    out.symmetry_expanded = true;
    out.symmetry_ops.push(SymOp::identity());

    let new_a = structure.cell.av * nx as f64;
    let new_b = structure.cell.bv * ny as f64;
    let new_c = structure.cell.cv * nz as f64;
    let _ = out.cell.set_from_vectors(new_a, new_b, new_c);

    let cell_count = (nx as usize) * (ny as usize) * (nz as usize);
    let total = structure.atoms.len().saturating_mul(cell_count);
    out.atoms.reserve(total);
    out.sites.reserve(total);
    let mut serial = 0usize;
    let source_cell = structure.cell;
    for iz in 0..nz {
        for iy in 0..ny {
            for ix in 0..nx {
                for src in &structure.atoms {
                    let wrapped = source_cell.wrap_fractional(src.frac).0;
                    let frac = DVec3::new(
                        (wrapped.x + ix as f64) / nx as f64,
                        (wrapped.y + iy as f64) / ny as f64,
                        (wrapped.z + iz as f64) / nz as f64,
                    );
                    let cart = out.cell.to_cart(frac);
                    serial += 1;
                    let symbol = element_symbol(src.z);
                    out.sites.push(AtomSite {
                        label: format!("{}{}", symbol, serial),
                        element: symbol.to_string(),
                        z: src.z,
                        frac,
                        cart,
                        occupancy: src.occupancy as f64,
                        ..Default::default()
                    });
                    out.atoms.push(Atom {
                        frac,
                        cart,
                        z: src.z,
                        site: out.sites.len() - 1,
                        sym_op: 0,
                        occupancy: src.occupancy,
                        generated: false,
                    });
                }
            }
        }
    }
    refresh_structure(&mut out);
    rebuild_bond_table(&mut out, &BondingOptions::default());
    out
}

/// Centers a non-periodic molecule at the origin, or shifts a periodic cell so
/// its centroid sits near `(0.5, 0.5, 0.5)`.
pub fn center_molecule_structure(structure: &mut Structure) {
    if structure.atoms.is_empty() {
        return;
    }
    if !structure.periodic || !structure.cell.valid {
        let mut avg = DVec3::ZERO;
        for a in &structure.atoms {
            avg += a.cart;
        }
        avg = avg / structure.atoms.len() as f64;
        for a in &mut structure.atoms {
            a.cart -= avg;
        }
        for s in &mut structure.sites {
            s.cart -= avg;
        }
        refresh_structure(structure);
        rebuild_bond_table(structure, &BondingOptions::default());
        return;
    }
    // Periodic: shift fractional coordinates so the average lands at (0.5,0.5,0.5).
    let cell = structure.cell;
    let mut avg_f = DVec3::ZERO;
    for a in &structure.atoms {
        avg_f += cell.wrap_fractional(a.frac).0;
    }
    avg_f = avg_f / structure.atoms.len() as f64;
    let delta = DVec3::new(0.5, 0.5, 0.5) - avg_f;
    for a in &mut structure.atoms {
        a.frac = cell.wrap_fractional(a.frac + delta).0;
        a.cart = cell.to_cart(a.frac);
    }
    for s in &mut structure.sites {
        s.frac = cell.wrap_fractional(s.frac + delta).0;
        s.cart = cell.to_cart(s.frac);
    }
    refresh_structure(structure);
    rebuild_bond_table(structure, &BondingOptions::default());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bonding::build_periodic_bonds;

    fn make_structure(
        cell: Option<(f64, f64, f64)>,
        sites: &[(i32, [f64; 3], &str)],
        atoms: &[(i32, [f64; 3], usize)],
    ) -> Structure {
        let mut structure = Structure {
            periodic: cell.is_some(),
            ..Default::default()
        };
        if let Some((a, b, c)) = cell {
            structure
                .cell
                .set_from_parameters(a, b, c, 90.0, 90.0, 90.0)
                .unwrap();
        }
        structure.symmetry_ops.push(SymOp::identity());
        for (z, frac, label) in sites {
            let frac_vec = DVec3::from_array(*frac);
            let cart = if structure.cell.valid {
                structure.cell.to_cart(frac_vec)
            } else {
                frac_vec
            };
            structure.sites.push(AtomSite {
                label: label.to_string(),
                element: element_symbol(*z).to_string(),
                z: *z,
                frac: frac_vec,
                cart,
                occupancy: 1.0,
                ..Default::default()
            });
        }
        for (z, frac, site) in atoms {
            let frac_vec = DVec3::from_array(*frac);
            let cart = if structure.cell.valid {
                structure.cell.to_cart(frac_vec)
            } else {
                frac_vec
            };
            structure.atoms.push(Atom {
                frac: frac_vec,
                cart,
                z: *z,
                site: *site,
                sym_op: 0,
                occupancy: 1.0,
                generated: false,
            });
        }
        refresh_structure(&mut structure);
        structure
    }

    fn halite() -> Structure {
        let a = 5.64;
        let sites = [(11, [0.0, 0.0, 0.0], "Na1"), (17, [0.5, 0.5, 0.5], "Cl1")];
        let atoms = [
            (11, [0.0, 0.0, 0.0], 0),
            (11, [0.0, 0.5, 0.5], 0),
            (11, [0.5, 0.0, 0.5], 0),
            (11, [0.5, 0.5, 0.0], 0),
            (17, [0.5, 0.5, 0.5], 1),
            (17, [0.5, 0.0, 0.0], 1),
            (17, [0.0, 0.5, 0.0], 1),
            (17, [0.0, 0.0, 0.5], 1),
        ];
        let mut s = make_structure(Some((a, a, a)), &sites, &atoms);
        let (bonds, _) = build_periodic_bonds(&s, &BondingOptions::default());
        s.bonds = bonds;
        s
    }

    fn diamond() -> Structure {
        let a = 3.567;
        let sites = [(6, [0.0, 0.0, 0.0], "C1")];
        let atoms = [
            (6, [0.0, 0.0, 0.0], 0),
            (6, [0.0, 0.5, 0.5], 0),
            (6, [0.5, 0.0, 0.5], 0),
            (6, [0.5, 0.5, 0.0], 0),
            (6, [0.25, 0.25, 0.25], 0),
            (6, [0.25, 0.75, 0.75], 0),
            (6, [0.75, 0.25, 0.75], 0),
            (6, [0.75, 0.75, 0.25], 0),
        ];
        let mut s = make_structure(Some((a, a, a)), &sites, &atoms);
        let (bonds, _) = build_periodic_bonds(&s, &BondingOptions::default());
        s.bonds = bonds;
        s
    }

    #[test]
    fn form_factors_match_cromer_mann_reference() {
        // f(0) equals the electron count of the neutral atom.
        assert!((atomic_form_factor(6, 0.0) - 5.9992).abs() < 1e-3);
        assert!((atomic_form_factor(8, 0.0) - 7.9994).abs() < 1e-3);
        assert!((atomic_form_factor(11, 0.0) - 10.9924).abs() < 5e-3);
        assert!((atomic_form_factor(17, 0.0) - 16.9998).abs() < 1e-2);
        assert_eq!(atomic_form_factor(0, 0.1), 0.0);
        assert_eq!(atomic_form_factor(-5, 0.1), 0.0);
        // Monotone decreasing with s for oxygen.
        let f_low = atomic_form_factor(8, 0.1);
        let f_high = atomic_form_factor(8, 0.5);
        assert!(f_low > f_high && f_high > 0.0);
        // Transuranics scale the Cf curve.
        let cf = atomic_form_factor(98, 0.2);
        let es = atomic_form_factor(99, 0.2);
        assert!((es - cf * 99.0 / 98.0).abs() < 1e-9);
    }

    #[test]
    fn halite_powder_xrd_matches_reference_peaks() {
        let s = halite();
        let params = XrdParams {
            wavelength: xrd_wavelength(XrdRadiation::CuKa),
            ..Default::default()
        };
        let pat = compute_powder_xrd(&s, &params);
        assert!(!pat.peaks.is_empty());
        assert!(!pat.profile.is_empty());
        assert_eq!(pat.reflections_tested > 0, true);
        let max_peak = pat
            .peaks
            .iter()
            .max_by(|a, b| a.intensity.partial_cmp(&b.intensity).unwrap())
            .expect("peaks");
        assert!(
            (max_peak.two_theta - 31.69).abs() < 0.25,
            "strongest peak at {}",
            max_peak.two_theta
        );
        assert!((max_peak.d_spacing - 2.820).abs() < 0.025);
        assert_eq!((max_peak.h, max_peak.k, max_peak.l), (2, 0, 0));
        let found_220 = pat
            .peaks
            .iter()
            .any(|p| (p.two_theta - 45.45).abs() < 0.35 && p.intensity > 35.0);
        assert!(found_220, "NaCl (220) near 45.45 deg must be strong");
        let forbidden_100 = pat
            .peaks
            .iter()
            .any(|p| (p.two_theta - 15.70).abs() < 0.5 && p.intensity > 1.0);
        assert!(
            !forbidden_100,
            "F-centred (100) must be systematically absent"
        );
        // Profile is normalised to <= 100.
        let max_prof = pat.profile.iter().cloned().fold(0.0f32, f32::max);
        assert!(max_prof <= 100.0 + 1e-3 && max_prof > 50.0);
        // Peaks are sorted by ascending 2-theta.
        assert!(pat
            .peaks
            .windows(2)
            .all(|w| w[0].two_theta <= w[1].two_theta));
        // Reflections with intensity above the threshold are all reported.
        assert!(pat.peaks.iter().all(|p| p.intensity >= 0.15 - 1e-9));
    }

    #[test]
    fn diamond_powder_xrd_shows_111_and_hides_200() {
        let s = diamond();
        let pat = compute_powder_xrd(&s, &XrdParams::default());
        let found_111 = pat
            .peaks
            .iter()
            .any(|p| (p.two_theta - 43.92).abs() < 0.4 && p.intensity > 80.0);
        assert!(found_111, "diamond (111) strong peak near 43.92 deg");
        let found_200 = pat
            .peaks
            .iter()
            .any(|p| (p.two_theta - 51.15).abs() < 0.5 && p.intensity > 1.0);
        assert!(!found_200, "diamond (200) d-glide absence");
    }

    #[test]
    fn xrd_truncation_and_invalid_inputs_are_safe() {
        let s = halite();
        let params = XrdParams {
            max_reflections: 10,
            ..Default::default()
        };
        let pat = compute_powder_xrd(&s, &params);
        assert!(pat.truncated);
        assert!(pat.reflections_tested >= 10);
        // Non-periodic / invalid structures return an empty profile scaffold.
        let empty = Structure::default();
        let pat = compute_powder_xrd(&empty, &XrdParams::default());
        assert!(pat.peaks.is_empty());
        assert!(!pat.profile.is_empty());
        // Pathological parameters are clamped, not fatal.
        let pat = compute_powder_xrd(
            &s,
            &XrdParams {
                wavelength: -1.0,
                two_theta_min: -5.0,
                two_theta_max: 1000.0,
                profile_step: 0.0,
                fwhm: 0.0,
                eta: 5.0,
                ..Default::default()
            },
        );
        assert!(pat.wavelength >= 0.05 && pat.profile_step >= 0.02);
        assert!(!pat.profile.is_empty());
    }

    #[test]
    fn xrd_csv_export_writes_full_table() {
        let s = halite();
        let pat = compute_powder_xrd(&s, &XrdParams::default());
        let dir = std::env::temp_dir();
        let path = dir.join(format!("crystal_mini_xrd_{}.csv", std::process::id()));
        export_xrd_csv(&pat, &path).expect("csv export");
        let text = std::fs::read_to_string(&path).expect("read csv");
        let _ = std::fs::remove_file(&path);
        assert!(text.len() > 500, "csv has data ({} bytes)", text.len());
        assert!(text.starts_with("# crystal++ Powder XRD Pattern\n"));
        assert!(text.contains("# Wavelength_A,1.5406\n"));
        assert!(text.contains("# 2Theta_Range_deg,5,90\n"));
        assert!(text.contains("2Theta_deg,d_A,h,k,l,Multiplicity,Intensity_rel,AbsF"));
        assert!(text.contains("# --- Continuous Profile ---"));
        let peak_lines = pat.peaks.len();
        let profile_lines = pat.profile.len();
        let body_lines = text.lines().count();
        assert!(body_lines > peak_lines + profile_lines);
        // Empty path is rejected.
        assert_eq!(
            export_xrd_csv(&pat, std::path::Path::new("")),
            Err("empty path".to_string())
        );
    }

    /// Synthetic structure with `count` oxygen atoms at deterministic
    /// quasi-random fractional positions inside a cubic cell of edge `a`.
    fn synthetic_atom_structure(a: f64, count: usize) -> Structure {
        let mut s = Structure {
            periodic: true,
            ..Default::default()
        };
        s.cell
            .set_from_parameters(a, a, a, 90.0, 90.0, 90.0)
            .expect("cell");
        s.symmetry_ops.push(SymOp::identity());
        s.atoms.reserve(count);
        for i in 0..count {
            let f = i as f64;
            let frac = DVec3::new(
                (f * 0.618_033_988_749_895).fract(),
                (f * 0.754_877_666_246_628).fract(),
                (f * 0.569_840_301_236_511).fract(),
            );
            s.atoms.push(Atom {
                frac,
                cart: s.cell.to_cart(frac),
                z: 8,
                site: 0,
                sym_op: 0,
                occupancy: 1.0,
                generated: false,
            });
        }
        s
    }

    #[test]
    fn xrd_work_budget_is_prechecked_per_slice() {
        // Audit R-4 regression: a 100k-atom cell in a ~68 A cube. The h=0
        // slice alone is 8,064 grid points x 100k scatterers = 8.06e8
        // evaluations, far above the 120M budget, so the slice must be refused
        // BEFORE it starts (the old h-boundary check ran the whole slice).
        let s = synthetic_atom_structure(68.0, 100_000);
        assert_eq!(s.atoms.len(), 100_000);
        let started = std::time::Instant::now();
        let pattern = compute_powder_xrd(&s, &XrdParams::default());
        let elapsed = started.elapsed();
        assert!(
            pattern.truncated,
            "over-budget pattern is flagged truncated"
        );
        assert_eq!(
            pattern.reflections_tested, 0,
            "no reflection slice may be started past the budget"
        );
        assert!(pattern.peaks.is_empty(), "no peaks from a refused slice");
        assert_eq!(pattern.profile.len(), 851);
        assert!(
            pattern.profile.iter().all(|v| v.is_finite() && *v == 0.0),
            "profile is empty-but-finite"
        );
        assert!(
            elapsed.as_secs_f64() < 5.0,
            "pre-check must keep the call fast, took {elapsed:?}"
        );

        // Partial-slice case: 6,000 atoms in the same cell. The h=0 slice costs
        // 8,064 x 6,000 = 48.4M evaluations (fits), the h=1 slice would cost
        // 16,129 x 6,000 = 96.8M > the remaining 71.6M budget (refused). The
        // h=0 slice is computed, then truncation is flagged.
        let partial = synthetic_atom_structure(68.0, 6_000);
        let started = std::time::Instant::now();
        let pattern = compute_powder_xrd(&partial, &XrdParams::default());
        let elapsed = started.elapsed();
        assert!(
            pattern.truncated,
            "second slice exceeds the remaining budget"
        );
        assert_eq!(
            pattern.reflections_tested, 8_064,
            "exactly the h=0 slice (k=0..63, l=-63..63 minus the 000 skip)"
        );
        assert!(!pattern.peaks.is_empty(), "h=0 slice still yields peaks");
        assert!(
            pattern.peaks.iter().all(|p| p.two_theta.is_finite()
                && p.d_spacing.is_finite()
                && p.intensity.is_finite()
                && p.intensity >= 0.15 - 1e-9),
            "peaks are finite and respect the intensity threshold"
        );
        assert!(pattern.profile.iter().all(|v| v.is_finite()));
        assert!(
            elapsed.as_secs_f64() < 20.0,
            "partial slice stays bounded, took {elapsed:?}"
        );
    }

    #[test]
    fn xrd_csv_export_is_atomic_and_cleans_up() {
        let s = halite();
        let pat = compute_powder_xrd(&s, &XrdParams::default());
        let dir =
            std::env::temp_dir().join(format!("crystal_mini_xrd_atomic_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let list_names = |dir: &std::path::Path| -> Vec<String> {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .map(|e| e.file_name().to_string_lossy().into_owned())
                        .collect()
                })
                .unwrap_or_default();
            names.sort();
            names
        };

        // 1. First export creates the destination file.
        let path = dir.join("pattern.csv");
        export_xrd_csv(&pat, &path).expect("first export");
        let first = std::fs::read(&path).expect("read first");
        assert!(first.len() > 500);
        assert!(String::from_utf8_lossy(&first).starts_with("# crystal++ Powder XRD Pattern\n"));
        assert_eq!(list_names(&dir), vec!["pattern.csv".to_string()]);

        // 2. Overwriting an existing destination replaces it atomically and
        //    leaves no temp file behind. (A longer profile appends one CSV row.)
        let mut bigger = pat.clone();
        bigger.profile.push(12.5);
        export_xrd_csv(&bigger, &path).expect("overwrite export");
        let second = std::fs::read(&path).expect("read second");
        assert!(second.len() > first.len());
        assert!(
            second.starts_with(&first[..]),
            "older bytes were replaced cleanly"
        );
        assert_eq!(list_names(&dir), vec!["pattern.csv".to_string()]);

        // 3. Failure: destination is an existing directory -> rename fails, the
        //    directory is untouched and the temp file is removed.
        let target_dir = dir.join("target-dir");
        std::fs::create_dir_all(&target_dir).expect("target dir");
        assert_eq!(
            export_xrd_csv(&pat, &target_dir).unwrap_err(),
            "write failed"
        );
        assert!(target_dir.is_dir());
        assert_eq!(
            list_names(&dir),
            vec!["pattern.csv".to_string(), "target-dir".to_string()]
        );

        // 4. Failure: parent directory does not exist -> open fails cleanly.
        let missing = dir.join("missing").join("pattern.csv");
        assert_eq!(
            export_xrd_csv(&pat, &missing).unwrap_err(),
            "could not open output file"
        );
        assert!(!missing.exists());

        // 5. Failure with an existing regular-file target: a read-only target
        //    cannot be replaced on Windows, so the old bytes must survive and
        //    the temp file must be removed. (POSIX rename would succeed, so the
        //    check is Windows-only.)
        #[cfg(windows)]
        {
            let readonly = dir.join("readonly.csv");
            std::fs::write(&readonly, b"previous content").expect("seed readonly target");
            let mut perms = std::fs::metadata(&readonly).expect("meta").permissions();
            perms.set_readonly(true);
            std::fs::set_permissions(&readonly, perms).expect("set readonly");
            assert_eq!(export_xrd_csv(&pat, &readonly).unwrap_err(), "write failed");
            assert_eq!(
                std::fs::read(&readonly).expect("read readonly target"),
                b"previous content",
                "a failed export must not modify the existing target"
            );
            // Clearing the read-only bit is only done to delete the test file
            // on Windows (the lint fires for the POSIX world-writable meaning).
            #[allow(clippy::permissions_set_readonly_false)]
            {
                let mut perms = std::fs::metadata(&readonly).expect("meta").permissions();
                perms.set_readonly(false);
                std::fs::set_permissions(&readonly, perms).expect("clear readonly");
            }
            let _ = std::fs::remove_file(&readonly);
        }

        // The successfully overwritten destination is byte-identical after all
        // failed attempts, and no temp files are left anywhere in the folder.
        assert_eq!(std::fs::read(&path).expect("read final"), second);
        let names = list_names(&dir);
        assert!(
            names.iter().all(|n| !n.contains(".tmp-")),
            "temp files leaked: {names:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn halite_rdf_metrics_and_planes() {
        let s = halite();
        let rdf = compute_rdf(&s, &RdfParams::default());
        assert!(!rdf.g.is_empty());
        assert_eq!(rdf.r.len(), rdf.g.len());
        assert!(
            (rdf.first_peak_r - 2.820).abs() < 0.05,
            "first shell {}",
            rdf.first_peak_r
        );
        assert!(rdf.max_g >= 1.0);
        assert_eq!(rdf.r.len(), 150);
        // Empty structure: still returns a valid bin scaffold.
        let empty = compute_rdf(&Structure::default(), &RdfParams::default());
        assert_eq!(empty.r.len(), 150);
        assert!(empty.first_peak_r == 0.0);

        let metrics = compute_crystal_metrics(&s);
        assert_eq!(metrics.system_en, "Cubic");
        assert!(
            (metrics.density_gcm3 - 2.165).abs() < 0.08,
            "density {}",
            metrics.density_gcm3
        );
        assert!(metrics.packing_fraction > 0.15 && metrics.packing_fraction < 0.95);
        assert!(metrics.void_fraction > 0.0 && metrics.void_fraction < 1.0);
        assert!((metrics.molar_mass - 4.0 * (22.98977 + 35.453)).abs() < 2.0);

        // Crystal system from cell only (no space-group number).
        let mut no_sg = s.clone();
        no_sg.space_group_number = 0;
        assert_eq!(compute_crystal_metrics(&no_sg).system_en, "Cubic");

        let mut cell = Cell::default();
        cell.set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
            .unwrap();
        assert!((interplanar_spacing(&cell, 1, 0, 0) - 5.0).abs() < 1e-6);
        assert!((interplanar_spacing(&cell, 1, 1, 0) - 5.0 / 2.0f64.sqrt()).abs() < 1e-6);
        assert!((interplanar_spacing(&cell, 1, 1, 1) - 5.0 / 3.0f64.sqrt()).abs() < 1e-6);
        assert_eq!(interplanar_spacing(&cell, 0, 0, 0), 0.0);
        assert!((interplanar_angle_degrees(&cell, 1, 0, 0, 1, 1, 1) - 54.73561).abs() < 1e-3);
        let normal = plane_normal_world(&cell, 1, 0, 0);
        assert!((normal.length() - 1.0).abs() < 1e-5);
        let dir = direction_world(&cell, 0, 0, 1);
        assert!((dir.length() - 1.0).abs() < 1e-5);
        let eq = lattice_plane_world_equation(&cell, IVec3::new(2, 2, 2), 1, 1, 1, 1.5);
        assert!((eq[0] * eq[0] + eq[1] * eq[1] + eq[2] * eq[2] - 1.0).abs() < 1e-5);
        // Default/invalid inputs.
        let bad = lattice_plane_world_equation(&cell, IVec3::new(1, 1, 1), 0, 0, 0, 0.5);
        assert_eq!(bad, [0.0, 1.0, 0.0, 0.0]);
    }

    #[test]
    fn lattice_plane_mesh_clips_to_supercell() {
        let mut cell = Cell::default();
        cell.set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
            .unwrap();
        let spec = LatticePlaneSpec {
            h: 1,
            k: 1,
            l: 1,
            offset: 1.5,
            ..Default::default()
        };
        let mesh = build_lattice_plane_mesh(&cell, IVec3::new(2, 2, 2), &spec).expect("plane mesh");
        assert!(mesh.polygon.len() >= 3);
        assert!((mesh.normal.length() - 1.0).abs() < 1e-5);
        assert!((mesh.d_spacing - 5.0 / 3.0f64.sqrt()).abs() < 1e-6);
        // x+y+z=1.5 cuts the corner of the [0,2]^3 block: a triangle.
        assert_eq!(mesh.polygon.len(), 3, "corner section is a triangle");
        // (111) through the centre of a 2x2x2 cubic block is a hexagon.
        let centre_spec = LatticePlaneSpec {
            h: 1,
            k: 1,
            l: 1,
            offset: 3.0,
            ..Default::default()
        };
        let centre_mesh = build_lattice_plane_mesh(&cell, IVec3::new(2, 2, 2), &centre_spec)
            .expect("centre plane");
        assert_eq!(
            centre_mesh.polygon.len(),
            6,
            "hexagonal section through a cube"
        );
        // The plane does not intersect the block when offset is out of range.
        let outside = LatticePlaneSpec {
            h: 1,
            k: 0,
            l: 0,
            offset: 5.0,
            ..Default::default()
        };
        assert!(build_lattice_plane_mesh(&cell, IVec3::new(1, 1, 1), &outside).is_none());
        // Degenerate plane and non-finite offset are rejected safely.
        let zero = LatticePlaneSpec {
            h: 0,
            k: 0,
            l: 0,
            ..Default::default()
        };
        assert!(build_lattice_plane_mesh(&cell, IVec3::new(1, 1, 1), &zero).is_none());
        let nan = LatticePlaneSpec {
            offset: f32::NAN,
            ..Default::default()
        };
        assert!(build_lattice_plane_mesh(&cell, IVec3::new(1, 1, 1), &nan).is_none());
        let invalid_cell = Cell::default();
        assert!(build_lattice_plane_mesh(&invalid_cell, IVec3::new(1, 1, 1), &spec).is_none());
    }

    #[test]
    fn dihedral_angles_and_reciprocal_metrics() {
        let trans = compute_dihedral_degrees(
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(2.0, -1.0, 0.0),
        );
        assert!((trans.abs() - 180.0).abs() < 1e-3, "trans = {trans}");
        let cis = compute_dihedral_degrees(
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(2.0, 1.0, 0.0),
        );
        assert!(cis.abs() < 1e-3, "cis = {cis}");
        let plus90 = compute_dihedral_degrees(
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 1.0),
        );
        assert!((plus90.abs() - 90.0).abs() < 1e-3, "orthogonal = {plus90}");
        // Degenerate bond vector.
        assert_eq!(
            compute_dihedral_degrees(Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, Vec3::ZERO),
            0.0
        );

        let mut cubic = Cell::default();
        cubic
            .set_from_parameters(5.0, 5.0, 5.0, 90.0, 90.0, 90.0)
            .unwrap();
        let recip = compute_reciprocal_metrics(&cubic);
        assert!(recip.valid);
        assert!((recip.a_star - 0.2).abs() < 1e-6);
        assert!((recip.alpha_star - 90.0).abs() < 1e-6);
        assert!((recip.volume_star - 1.0 / 125.0).abs() < 1e-6);
        let invalid = compute_reciprocal_metrics(&Cell::default());
        assert!(!invalid.valid);
        // Hexagonal reciprocal angles: a* = b* = 2/(sqrt(3) a), gamma* = 60.
        let mut hex = Cell::default();
        hex.set_from_parameters(4.0, 4.0, 6.0, 90.0, 90.0, 120.0)
            .unwrap();
        let r = compute_reciprocal_metrics(&hex);
        assert!(r.valid);
        assert!(
            (r.gamma_star - 60.0).abs() < 1e-4,
            "gamma* = {}",
            r.gamma_star
        );
        assert!((r.alpha_star - 90.0).abs() < 1e-4 && (r.beta_star - 90.0).abs() < 1e-4);
    }

    #[test]
    fn saed_halite_along_001_respects_extinctions() {
        let s = halite();
        let params = SaedParams {
            zone_axis: IVec3::new(0, 0, 1),
            max_inv_d: 1.2,
            ..Default::default()
        };
        let saed = compute_saed_pattern(&s, &params);
        assert!(!saed.spots.is_empty());
        assert!(saed.spots[0].transmitted);
        assert_eq!(saed.spots[0].rel_intensity, 100.0);
        let has = |h: i32, k: i32, l: i32| {
            saed.spots
                .iter()
                .any(|s| s.h == h && s.k == k && s.l == l && !s.transmitted)
        };
        assert!(has(2, 0, 0), "(200) allowed");
        assert!(has(2, 2, 0), "(220) allowed");
        assert!(!has(1, 0, 0), "(100) forbidden");
        assert!(!has(1, 1, 0), "(110) forbidden");
        // Every non-transmitted spot lies in the zone plane and within gMax.
        // The zone law for [u v w] = [0 0 1] is h*0 + k*0 + l*1 = l = 0.
        for spot in saed.spots.iter().filter(|s| !s.transmitted) {
            assert_eq!(
                spot.h * params.zone_axis.x
                    + spot.k * params.zone_axis.y
                    + spot.l * params.zone_axis.z,
                0,
                "spots along [001] lie in the zero-order Laue zone"
            );
            let g = (spot.gx * spot.gx + spot.gy * spot.gy).sqrt();
            assert!(g <= 1.2 + 1e-3, "spot g = {g}");
            assert!(spot.d_spacing > 0.0);
            assert!(spot.rel_intensity >= 0.2 - 1e-9);
        }
        assert!(!saed.x_axis_label.is_empty());
        assert!(!saed.y_axis_label.is_empty());
        // Empty/invalid and non-periodic structures are safe.
        let empty = compute_saed_pattern(&Structure::default(), &SaedParams::default());
        assert!(empty.spots.is_empty());
        // Zero zone axis falls back to [001].
        let fallback = compute_saed_pattern(
            &s,
            &SaedParams {
                zone_axis: IVec3::ZERO,
                max_inv_d: 1.2,
                ..Default::default()
            },
        );
        assert_eq!(fallback.zone_axis, IVec3::new(0, 0, 1));
        assert!(fallback.spots.len() > 1);
        // Non-positive max index is clamped safely.
        let clamped = compute_saed_pattern(
            &s,
            &SaedParams {
                zone_axis: IVec3::new(0, 0, 1),
                max_inv_d: 1.2,
                max_index: 0,
                ..Default::default()
            },
        );
        assert!(clamped.spots.len() <= 1);
    }

    #[test]
    fn hostile_saed_parameters_stay_bounded() {
        // Large cell (a = 100 A) with two atoms: without the index clamp the
        // candidate loop would explore millions of indices.
        let s = make_structure(
            Some((100.0, 100.0, 100.0)),
            &[(11, [0.0, 0.0, 0.0], "Na1"), (17, [0.5, 0.5, 0.5], "Cl1")],
            &[(11, [0.0, 0.0, 0.0], 0), (17, [0.5, 0.5, 0.5], 1)],
        );
        let saed = compute_saed_pattern(
            &s,
            &SaedParams {
                zone_axis: IVec3::new(0, 0, 1),
                max_inv_d: 4.0,
                min_relative_intensity: 0.0,
                default_biso: 0.5,
                max_index: 1_000_000,
            },
        );
        assert!(
            saed.spots
                .iter()
                .all(|spot| spot.h.abs() <= 32 && spot.k.abs() <= 32),
            "Miller indices stay within the clamped range"
        );
        assert!(saed.spots.len() < 100_000);
        assert!(saed.spots.iter().all(|spot| spot.gx.is_finite()
            && spot.gy.is_finite()
            && spot.rel_intensity.is_finite()));
        // Hostile RDF / XRD parameters stay finite and bounded.
        let rdf = compute_rdf(
            &s,
            &RdfParams {
                r_min: f64::NAN,
                r_max: f64::INFINITY,
                bins: usize::MAX,
                sigma: f64::INFINITY,
            },
        );
        assert_eq!(rdf.r.len(), rdf.g.len());
        assert!(rdf.g.iter().all(|v| v.is_finite()));
        assert!(rdf.r.len() <= 512);
        let xrd = compute_powder_xrd(
            &s,
            &XrdParams {
                wavelength: f64::NAN,
                two_theta_min: f64::NAN,
                two_theta_max: f64::INFINITY,
                profile_step: f64::NAN,
                fwhm: f64::NAN,
                eta: f64::INFINITY,
                default_biso: f64::NAN,
                min_relative_intensity: f64::NAN,
                max_reflections: 0,
            },
        );
        assert!(xrd.profile.len() <= 2_000_000);
        assert!(xrd.profile.iter().all(|v| v.is_finite()));
        assert!(xrd.peaks.len() <= 200_000);
        assert!(xrd.peaks.iter().all(|p| p.two_theta.is_finite()
            && p.d_spacing.is_finite()
            && p.intensity.is_finite()));
    }

    #[test]
    fn halite_octahedron_metrics_match_reference() {
        let s = halite();
        let metrics = analyze_polyhedra(&s, &[11]);
        assert_eq!(metrics.len(), 1, "one unique Na site");
        let pm = &metrics[0];
        assert_eq!(pm.site_index, 0);
        assert_eq!(pm.center_z, 11);
        assert_eq!(pm.site_label, "Na1");
        assert_eq!(pm.multiplicity, 4);
        assert_eq!(pm.coordination_number, 6);
        assert!((pm.econ - 6.0).abs() < 1e-3, "ECoN = {}", pm.econ);
        assert!(
            (pm.distortion_index).abs() < 1e-4,
            "D = {}",
            pm.distortion_index
        );
        let half_a = s.cell.a * 0.5;
        let exact_vol = (4.0 / 3.0) * half_a * half_a * half_a;
        assert!(
            (pm.volume - exact_vol).abs() < 1e-2,
            "volume {} vs {}",
            pm.volume,
            exact_vol
        );
        assert_eq!(pm.shape_en, "Octahedral");
        assert_eq!(pm.shape_zh, "八面体");
        assert!(
            pm.angle_variance.abs() < 1e-3,
            "ideal octahedron angle variance 0"
        );
        assert!((pm.mean_bond_length - 2.82).abs() < 1e-3);
        assert!((pm.min_bond_length - 2.82).abs() < 1e-3);
        assert!((pm.max_bond_length - 2.82).abs() < 1e-3);

        // Chlorine octahedra as well (all sites when center list is empty).
        let all = analyze_polyhedra(&s, &[]);
        assert_eq!(all.len(), 2);
        // Sorted by descending coordination then descending center_z: Cl (17) first.
        assert_eq!(all[0].center_z, 17);
        assert_eq!(all[1].center_z, 11);
        assert!(all.iter().all(|m| m.coordination_number == 6));
        // Unknown element filter yields nothing; empty structure is safe.
        assert!(analyze_polyhedra(&s, &[99]).is_empty());
        assert!(analyze_polyhedra(&Structure::default(), &[]).is_empty());
    }

    #[test]
    fn tetrahedron_and_square_planar_classification() {
        // Tetrahedral directions.
        let t = [
            DVec3::new(1.0, 1.0, 1.0).normalized(),
            DVec3::new(1.0, -1.0, -1.0).normalized(),
            DVec3::new(-1.0, 1.0, -1.0).normalized(),
            DVec3::new(-1.0, -1.0, 1.0).normalized(),
        ];
        let (en, zh, var) = classify_coordination_geometry(4, &t);
        assert_eq!(en, "Tetrahedral");
        assert_eq!(zh, "四面体");
        assert!(var < 1e-2, "ideal tetrahedron variance {var}");
        // Square planar directions.
        let sp = [
            DVec3::new(1.0, 0.0, 0.0),
            DVec3::new(-1.0, 0.0, 0.0),
            DVec3::new(0.0, 1.0, 0.0),
            DVec3::new(0.0, -1.0, 0.0),
        ];
        let (en, _, var) = classify_coordination_geometry(4, &sp);
        assert_eq!(en, "Square planar");
        assert!(var < 1e-2);
        // Linear and bent.
        let lin = [DVec3::new(1.0, 0.0, 0.0), DVec3::new(-1.0, 0.0, 0.0)];
        assert_eq!(classify_coordination_geometry(2, &lin).0, "Linear");
        let bent = [DVec3::new(1.0, 0.0, 0.0), DVec3::new(0.0, 1.0, 0.0)];
        assert_eq!(classify_coordination_geometry(2, &bent).0, "Bent");
        // Trigonal planar.
        let tp = [
            DVec3::new(1.0, 0.0, 0.0),
            DVec3::new(-0.5, 0.8660254, 0.0),
            DVec3::new(-0.5, -0.8660254, 0.0),
        ];
        assert_eq!(classify_coordination_geometry(3, &tp).0, "Trigonal planar");
        // Five, seven, eight and twelve coordinate fallbacks.
        assert_eq!(classify_coordination_geometry(5, &[]).0, "Square pyramidal");
        assert_eq!(classify_coordination_geometry(7, &[]).0, "7-coordinate");
        assert_eq!(
            classify_coordination_geometry(8, &[]).0,
            "Cubic / Antiprismatic"
        );
        assert_eq!(classify_coordination_geometry(12, &[]).0, "Cuboctahedral");
        assert_eq!(classify_coordination_geometry(10, &[]).0, "Polyhedral");
    }

    #[test]
    fn convex_hull_volume_of_platonic_shapes() {
        // Octahedron with vertices on the axes: volume = 4/3 * r^3.
        let r = 1.5;
        let oct = [
            DVec3::new(r, 0.0, 0.0),
            DVec3::new(-r, 0.0, 0.0),
            DVec3::new(0.0, r, 0.0),
            DVec3::new(0.0, -r, 0.0),
            DVec3::new(0.0, 0.0, r),
            DVec3::new(0.0, 0.0, -r),
        ];
        let expected = (4.0 / 3.0) * r * r * r;
        let vol = compute_convex_hull_volume(&oct);
        assert!(
            (vol - expected).abs() < 1e-6,
            "octahedron volume {vol} vs {expected}"
        );
        // Tetrahedron with edge length 2*sqrt(2): volume = a^3/(6*sqrt(2)) = 8/3.
        let tet = [
            DVec3::new(1.0, 1.0, 1.0),
            DVec3::new(1.0, -1.0, -1.0),
            DVec3::new(-1.0, 1.0, -1.0),
            DVec3::new(-1.0, -1.0, 1.0),
        ];
        let vol = compute_convex_hull_volume(&tet);
        assert!((vol - 8.0 / 3.0).abs() < 1e-6, "tetrahedron volume {vol}");
        // Cube of side 2 (coplanar faces): volume 8.
        let cube: Vec<DVec3> = (-1..=1)
            .step_by(2)
            .flat_map(|x| {
                (-1..=1).step_by(2).flat_map(move |y| {
                    (-1..=1)
                        .step_by(2)
                        .map(move |z| DVec3::new(x as f64, y as f64, z as f64))
                })
            })
            .collect();
        assert_eq!(cube.len(), 8);
        let vol = compute_convex_hull_volume(&cube);
        assert!((vol - 8.0).abs() < 1e-6, "cube volume {vol}");
        // Degenerate inputs.
        assert_eq!(compute_convex_hull_volume(&[]), 0.0);
        assert_eq!(compute_convex_hull_volume(&[DVec3::ZERO; 4]), 0.0);
        let planar = [
            DVec3::new(0.0, 0.0, 0.0),
            DVec3::new(1.0, 0.0, 0.0),
            DVec3::new(0.0, 1.0, 0.0),
            DVec3::new(1.0, 1.0, 0.0),
        ];
        assert_eq!(compute_convex_hull_volume(&planar), 0.0);
    }

    #[test]
    fn site_multiplicities_and_transformations() {
        let s = halite();
        let wyckoff = compute_site_multiplicities(&s);
        assert_eq!(wyckoff.len(), 2);
        assert_eq!(wyckoff[0].site_index, 0);
        assert_eq!(wyckoff[0].multiplicity, 4);
        assert_eq!(wyckoff[0].coordination_number, 6);
        assert_eq!(wyckoff[0].label, "Na1");
        assert_eq!(wyckoff[1].multiplicity, 4);
        assert_eq!(wyckoff[1].z, 17);
        assert_eq!(wyckoff[1].coordination_number, 6);
        // Fallback grouping when sites are missing.
        let mut no_sites = s.clone();
        no_sites.sites.clear();
        let fallback = compute_site_multiplicities(&no_sites);
        assert_eq!(fallback.len(), 2);
        assert!(fallback.iter().all(|w| w.site_index == usize::MAX));
        assert!(fallback.iter().all(|w| w.multiplicity == 4));
        assert!(compute_site_multiplicities(&Structure::default()).is_empty());

        // 2x2x2 P1 supercell: 64 atoms, sg 1, a' = 2a.
        let p1 = make_supercell_structure(&s, IVec3::new(2, 2, 2));
        assert_eq!(p1.atoms.len(), 64);
        assert_eq!(p1.sites.len(), 64);
        assert_eq!(p1.space_group_number, 1);
        assert_eq!(p1.space_group_name, "P 1");
        assert!(p1.periodic && p1.symmetry_expanded);
        assert!((p1.cell.a - s.cell.a * 2.0).abs() < 1e-4);
        assert!((p1.cell.volume - s.cell.volume * 8.0).abs() < 1e-2);
        assert_eq!(p1.title, format!(" (2x2x2 P1)"));
        assert!(!p1.bonds.is_empty());
        // Repetition counts are clamped to 1..=8; 1x1x1 returns a copy.
        let same = make_supercell_structure(&s, IVec3::new(1, 1, 1));
        assert_eq!(same.atoms.len(), 8);
        let clamped_low = make_supercell_structure(&s, IVec3::new(0, -3, 1));
        assert_eq!(clamped_low.atoms.len(), 8);
        // Non-periodic structures are returned unchanged.
        let molecule = make_structure(
            None,
            &[(8, [0.0, 0.0, 0.0], "O1")],
            &[(8, [0.0, 0.0, 0.0], 0)],
        );
        let copied = make_supercell_structure(&molecule, IVec3::new(2, 2, 2));
        assert_eq!(copied.atoms.len(), 1);

        // wrap_atoms_to_unit_cell moves out-of-cell atoms back into [0, 1).
        let mut unwrapped = s.clone();
        unwrapped.atoms[0].frac = DVec3::new(-1.0, 2.25, 0.5);
        unwrapped.atoms[0].cart = unwrapped.cell.to_cart(unwrapped.atoms[0].frac);
        wrap_atoms_to_unit_cell(&mut unwrapped);
        let f = unwrapped.atoms[0].frac;
        assert!(
            (0.0..1.0).contains(&f.x) && (0.0..1.0).contains(&f.y) && (0.0..1.0).contains(&f.z)
        );
        assert!((f.x - 0.0).abs() < 1e-9 && (f.y - 0.25).abs() < 1e-9);
        assert!(!unwrapped.bonds.is_empty());
        // Non-periodic wrap is a no-op.
        let mut mol = molecule.clone();
        wrap_atoms_to_unit_cell(&mut mol);
        assert_eq!(mol.atoms.len(), 1);

        // center_molecule_structure: non-periodic molecule centroid -> origin.
        let mut water = make_structure(
            None,
            &[(8, [5.0, 5.0, 5.0], "O1")],
            &[
                (8, [5.0, 5.0, 5.0], 0),
                (1, [5.96, 5.0, 5.0], 0),
                (1, [4.76, 5.93, 5.0], 0),
            ],
        );
        center_molecule_structure(&mut water);
        let mut sum = DVec3::ZERO;
        for a in &water.atoms {
            sum += a.cart;
        }
        let mean = sum / water.atoms.len() as f64;
        assert!(mean.length() < 1e-9, "centroid {mean:?}");
        assert_eq!(water.bonds.len(), 2, "water bonds rebuilt after centering");

        // Periodic centering moves the wrapped centroid to (0.5, 0.5, 0.5).
        let mut periodic = halite();
        periodic.atoms[0].frac = DVec3::new(0.1, 0.1, 0.1);
        center_molecule_structure(&mut periodic);
        let mut mean = DVec3::ZERO;
        for a in &periodic.atoms {
            mean += periodic.cell.wrap_fractional(a.frac).0;
        }
        mean = mean / periodic.atoms.len() as f64;
        for axis in 0..3 {
            assert!((mean[axis] - 0.5).abs() < 1e-6, "centroid {mean:?}");
        }
        // Empty structure is a no-op.
        let mut empty = Structure::default();
        center_molecule_structure(&mut empty);
        assert!(empty.atoms.is_empty());
    }
}
