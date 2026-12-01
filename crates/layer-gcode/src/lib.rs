//! G-code writing, parsing, printer profiles and print simulation.

pub mod parser;
pub mod profile;
pub mod sim;
pub mod writer;

pub use parser::{
    parse_gcode, parse_gcode_with, MachineState, Move, MoveKind, ParseError, ParseLimits, Program,
};
pub use profile::{
    filament_area, MaterialProfile, PrinterProfile,
};
pub use sim::{
    move_duration, simulate, simulate_for_printer, simulate_gcode, SimOptions, Simulation,
};
pub use writer::{
    layer_comment, write_gcode, GcodeSettings, LayerPaths, PathRole, Toolpath, WriteResult,
    WriteStats,
};
