use super::{ManageReply, Operation, Reply};
use rokan_collect::route::{RouteRequest, RouteUpdate};

pub(super) fn run(op: &mut Operation<'_>, request: &RouteRequest) -> Reply {
    let frame = |data| ManageReply::Data { data, truncated: false }.encode();
    let mut result = Ok(());
    let outcome = rokan_probe::run(request, &mut |report| {
        result = match report {
            None => op.check(),
            Some(report) => frame(RouteUpdate::Report(report.clone())).and_then(|bytes| op.chunk(&bytes)),
        };
        result.is_ok()
    });
    result?;
    match outcome {
        Ok(()) => Ok(Vec::new()),
        Err(fault) => frame(RouteUpdate::Failed(fault)),
    }
}

#[cfg(test)]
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
