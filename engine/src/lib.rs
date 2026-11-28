// SPDX-License-Identifier: Apache-2.0
//! PCBCraft engine: automatic placement and routing for printed circuit boards.
//!
//! KiCad board files go in and come out. The engine has no dependencies and every run is
//! reproducible from its parameters and seed.

pub mod board;
pub mod drc;
pub mod fab;
pub mod geom;
pub mod import;
pub mod json;
pub mod kicad;
pub mod maker;
pub mod place;
pub mod project;
pub mod rng;
pub mod route;
pub mod scene;
pub mod sexpr;
pub mod svg;
pub mod synth;
pub mod template;
pub mod testpoints;
