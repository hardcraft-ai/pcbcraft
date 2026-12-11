// SPDX-License-Identifier: Apache-2.0
//! PCBCraft engine: automatic placement and routing for printed circuit boards.
//!
//! KiCad board files go in and come out. The engine has no dependencies and every run is
//! reproducible from its parameters and seed.

// The grid code indexes several parallel arrays by cell and layer at once; iterator chains would
// hide which arrays move together. The search takes its whole context as arguments on purpose.
#![allow(clippy::needless_range_loop, clippy::too_many_arguments)]

pub mod access;
pub mod alike;
pub mod assembly;
pub mod board;
pub mod calc;
pub mod bench;
pub mod centre;
pub mod changes;
pub mod classes;
pub mod copper;
pub mod code2d;
pub mod datasheet;
pub mod diff;
pub mod drc;
pub mod eagle;
pub mod enclosure;
pub mod entries;
pub mod explore;
pub mod fiducial;
pub mod follow;
pub mod fab;
pub mod fabdrawing;
pub mod frame;
pub mod geom;
pub mod hdi;
pub mod habits;
pub mod import;
pub mod jig;
pub mod json;
pub mod kicad;
pub mod lend;
pub mod lines;
pub mod maker;
pub mod memory;
pub mod mill;
pub mod learn;
pub mod link;
pub mod marks;
pub mod names;
pub mod optimise;
pub mod package;
pub mod parts;
pub mod pair;
pub mod place;
pub mod planes;
pub mod probe;
pub mod quote;
pub mod board_report;
pub mod proof;
pub mod release;
pub mod report;
pub mod review;
pub mod reviewers;
pub mod variant;
pub mod rework;
pub mod room;
pub mod project;
pub mod rng;
pub mod route;
pub mod scene;
pub mod schematic;
pub mod same;
pub mod schedit;
pub mod schstyle;
pub mod service;
pub mod sense;
pub mod session;
pub mod share;
pub mod shunt;
pub mod silk;
pub mod sexpr;
pub mod svg;
pub mod svgin;
pub mod synth;
pub mod template;
pub mod support;
pub mod testpoints;
pub mod tune;
pub mod update;
pub mod models;
pub mod notes;
pub mod crash;
pub mod snippet;
pub mod watch;
pub mod style;
pub mod tighten;
pub mod widen;
pub mod workspace;
