// `mooncake.service`: the errors of requests to Roblox's web services, such as looking up a user,
// checking a purchase or teleporting (DESIGN.md §3.9). Built into the compiler, and written next to
// the output only when a file uses it.

/// Why a request to a Roblox web service failed.
pub sealed class ServiceError;

/// The service answered with an error status, such as 429 for too many requests.
pub class Status(pub let code: Int, pub let message: String) : ServiceError();

/// Any other failure, such as a user that doesn't exist.
pub class Other(pub let code: Int?, pub let message: String) : ServiceError();

impl ServiceError {
    /// The error a failure message describes: `"… HTTP 429 (Too Many Requests)"`.
    pub fn fromMessage(message: String) -> ServiceError {
        let at = message.find("HTTP ");
        if at != nil {
            let code = message.sub(at + 5, at + 8).toInt();
            if code != nil {
                return Status(code, message);
            }
        }
        Other(nil, message)
    }
}
