// A shared module can import only shared modules.
import server.secrets;

pub fn leak() -> String {
    secrets.token()
}
