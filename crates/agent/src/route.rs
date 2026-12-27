//! `follow` gets each report encoded, and nothing when it only has to look whether the client is still there.

use rokan_collect::manage::{ManageError, ManageReply};
use rokan_collect::route::{RouteRequest, RouteUpdate};

pub(crate) fn run(request: &RouteRequest, mut follow: impl FnMut(Option<&[u8]>) -> Result<(), ManageError>) -> Result<Vec<u8>, ManageError> {
    let frame = |data| ManageReply::Data { data, truncated: false }.encode();
    let mut result = Ok(());
    let outcome = rokan_probe::run(request, &mut |report| {
        result = match report {
            None => follow(None),
            Some(report) => frame(RouteUpdate::Report(report.clone())).and_then(|bytes| follow(Some(&bytes))),
        };
        result.is_ok()
    });
    result?;
    match outcome {
        Ok(()) => Ok(Vec::new()),
        Err(fault) => frame(RouteUpdate::Failed(fault)),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use crate::serve::tests::{ROUTE, ask, client, setup};
    use rokan_collect::Head;

    #[test]
    fn route_fault_is_a_frame() {
        let (_dir, _ring, server) = setup(crate::LIMITS, Vec::new);
        let mut stream = client(&server);
        assert_eq!(ask(&mut stream, ROUTE).1, br#"{"data":{"failed":"address"},"truncated":false}"#);
        assert_eq!(ask(&mut stream, b"").0, Head::Ok(0));
    }
}
