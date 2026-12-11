use log::info;
use rbxlx_to_rojo::{filesystem::FileSystem, process_instructions};
use std::{
    fmt,
    fs::File,
    io::{self, BufReader, Write},
    path::{Path, PathBuf},
    sync::{Arc, RwLock},
};

#[derive(Debug)]
enum Problem {
    BinaryDecodeError(rbx_binary::DecodeError),
    InvalidFile,
    IoError(&'static str, io::Error),
    DialogCancelled,
    XmlDecodeError(rbx_xml::DecodeError),
}

impl fmt::Display for Problem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BinaryDecodeError(error) => {
                write!(formatter, "Could not decode Roblox binary file: {error}")
            }
            Self::InvalidFile => write!(
                formatter,
                "Unsupported extension. Expected .rbxl, .rbxm, .rbxlx, or .rbxmx."
            ),
            Self::IoError(action, error) => write!(formatter, "Could not {action}: {error}"),
            Self::DialogCancelled => write!(formatter, "No file or output folder was selected."),
            Self::XmlDecodeError(error) => {
                write!(formatter, "Could not decode Roblox XML file: {error}")
            }
        }
    }
}

struct WrappedLogger {
    logger: env_logger::Logger,
    log_file: Arc<RwLock<Option<File>>>,
}

impl log::Log for WrappedLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        self.logger.enabled(metadata)
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.enabled(record.metadata()) {
            self.logger.log(record);
            if let Ok(mut slot) = self.log_file.write() {
                if let Some(file) = slot.as_mut() {
                    let _ = writeln!(file, "{}", record.args());
                }
            }
        }
    }

    fn flush(&self) {
        if let Ok(mut slot) = self.log_file.write() {
            if let Some(file) = slot.as_mut() {
                let _ = file.flush();
            }
        }
    }
}

fn choose_input_file() -> Result<PathBuf, Problem> {
    if let Some(path) = std::env::args_os().nth(1) {
        return Ok(PathBuf::from(path));
    }
    rfd::FileDialog::new()
        .add_filter("Roblox place/model", &["rbxl", "rbxm", "rbxlx", "rbxmx"])
        .pick_file()
        .ok_or(Problem::DialogCancelled)
}

fn choose_output_folder(input: &Path) -> Result<PathBuf, Problem> {
    if let Some(path) = std::env::args_os().nth(2) {
        return Ok(PathBuf::from(path));
    }
    let mut dialog = rfd::FileDialog::new();
    if let Some(parent) = input.parent() {
        dialog = dialog.set_directory(parent);
    }
    dialog.pick_folder().ok_or(Problem::DialogCancelled)
}

fn routine() -> Result<(), Problem> {
    let logger = env_logger::Builder::new()
        .filter_level(log::LevelFilter::Info)
        .build();
    let log_file = Arc::new(RwLock::new(None));
    log::set_boxed_logger(Box::new(WrappedLogger {
        logger,
        log_file: Arc::clone(&log_file),
    }))
    .map_err(|error| Problem::IoError("initialize logging", io::Error::other(error)))?;
    log::set_max_level(log::LevelFilter::Info);

    info!("rbxlx-to-rojo {}", env!("CARGO_PKG_VERSION"));
    info!("Select a Roblox place/model file.");
    let file_path = choose_input_file()?;
    let extension = file_path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .ok_or(Problem::InvalidFile)?;

    info!("Opening {}", file_path.display());
    let file =
        File::open(&file_path).map_err(|error| Problem::IoError("open the input file", error))?;
    let reader = BufReader::new(file);
    info!("Decoding place/model file...");

    let tree = match extension.as_str() {
        "rbxlx" | "rbxmx" => {
            rbx_xml::from_reader_default(reader).map_err(Problem::XmlDecodeError)?
        }
        "rbxl" | "rbxm" => {
            rbx_binary::from_reader_default(reader).map_err(Problem::BinaryDecodeError)?
        }
        _ => return Err(Problem::InvalidFile),
    };

    let output_root = choose_output_folder(&file_path)?;
    let project_name = file_path
        .file_stem()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| std::ffi::OsStr::new("RojoProject"));
    let project_root = output_root.join(project_name);
    let mut filesystem = FileSystem::from_root(project_root.clone().into());

    let log_path = output_root.join("rbxlx-to-rojo.log");
    let log =
        File::create(&log_path).map_err(|error| Problem::IoError("create the log file", error))?;
    *log_file
        .write()
        .map_err(|_| Problem::IoError("lock the log file", io::Error::other("lock poisoned")))? =
        Some(log);

    info!("Converting Roblox instances into a Rojo project...");
    process_instructions(&tree, &mut filesystem);
    info!("Conversion complete. Project: {}", project_root.display());
    info!("Log: {}", log_path.display());
    Ok(())
}

fn main() {
    if let Err(error) = routine() {
        eprintln!("rbxlx-to-rojo failed: {error}");
        std::process::exit(1);
    }
}
