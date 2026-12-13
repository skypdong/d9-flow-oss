//! Loopback listener and isolated catalog configuration.

use std::{env, io, net::SocketAddr, path::PathBuf};

pub const DEFAULT_API_PORT: u16 = 5090;
pub const DEFAULT_FRONTEND_PORT: u16 = 5174;
const DATA_DIRECTORY_NAME: &str = "D9Flow";
// Read the previous Rust catalog when it is still the only configured store.
const PREVIOUS_DATA_DIRECTORY_NAME: &str = "PhoenixMiniRust";
const PREVIOUS_DATA_DIRECTORY_ENV: &str = "PHOENIX_DATA_DIR";

/**

* Configuration shared by the executable and HTTP boundary.

*/
#[derive(Clone)]
pub struct Config {
    /**
     * Loopback port used by the HTTP API.
     */
    pub api_port: u16,
    /**
     * Local browser origin port accepted by the API.
     */
    pub frontend_port: u16,
    /**
     * Independent migration data directory.
     */
    pub data_dir: PathBuf,
    /**
     * Optional folder explicitly shared for repository browsing.
     */
    pub repository_root: Option<PathBuf>,
}

impl Config {
    /**
     * Reads independent migration settings without consulting the old app's files.
     */
    pub fn from_env() -> io::Result<Self> {
        let data_dir = if let Some(path) =
            env::var_os("D9_DATA_DIR").or_else(|| env::var_os(PREVIOUS_DATA_DIRECTORY_ENV))
        {
            PathBuf::from(path)
        } else if let Some(path) = env::var_os("LOCALAPPDATA") {
            let local_data = PathBuf::from(path);
            let branded = local_data.join(DATA_DIRECTORY_NAME);
            let previous = local_data.join(PREVIOUS_DATA_DIRECTORY_NAME);
            if !branded.exists() && previous.is_dir() {
                previous
            } else {
                branded
            }
        } else {
            env::current_dir()?.join(".data")
        };
        Ok(Self {
            api_port: read_port("D9_API_PORT", DEFAULT_API_PORT)?,
            frontend_port: read_port("D9_FRONTEND_PORT", DEFAULT_FRONTEND_PORT)?,
            data_dir,
            repository_root: env::var_os("D9_REPOSITORIES_ROOT")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
        })
    }

    /**

    * Returns the fixed loopback address; configuration cannot expose a public listener.

    */
    pub fn address(&self) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], self.api_port))
    }

    /**

    * Recognizes only the configured local browser and API origins.

    */
    pub fn allows_origin(&self, origin: &str) -> bool {
        [self.api_port, self.frontend_port].iter().any(|port| {
            origin == format!("http://127.0.0.1:{port}")
                || origin == format!("http://localhost:{port}")
        })
    }

    /**

    * Rejects foreign Host headers, including DNS rebinding to the loopback listener.

    */
    pub fn allows_host(&self, host: &str) -> bool {
        host == format!("127.0.0.1:{}", self.api_port)
            || host == format!("localhost:{}", self.api_port)
    }
}

/**

* Parses a nonzero listener port and reports invalid configuration before startup.

*/
fn read_port(name: &str, fallback: u16) -> io::Result<u16> {
    match env::var(name) {
        Ok(value) => value
            .parse::<u16>()
            .ok()
            .filter(|port| *port != 0)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{name} must be a port from 1 to 65535."),
                )
            }),
        Err(env::VarError::NotPresent) => Ok(fallback),
        Err(error) => Err(io::Error::new(io::ErrorKind::InvalidInput, error)),
    }
}
