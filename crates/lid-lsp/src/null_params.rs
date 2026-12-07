//! Accept JSON-RPC messages whose `params` is `null`.
//!
//! The LSP spec lets a client send `"params": null` on requests and
//! notifications that take no parameters (`shutdown`, `exit`, …), and
//! `LSP4IJ` does. tower-lsp routes such a message as if a value had been
//! passed and answers `-32602 Unexpected params: null`, so the `IntelliJ` client's
//! shutdown handshake failed on every close. A `null` carries nothing, so
//! dropping it before routing is lossless.

use std::task::{Context, Poll};

use serde_json::Value;
use tower::Service;
use tower_lsp::jsonrpc::Request;

/// Wraps the LSP service and strips `"params": null` from every message.
#[derive(Debug)]
pub(crate) struct DropNullParams<S>(pub(crate) S);

impl<S: Service<Request>> Service<Request> for DropNullParams<S> {
    type Response = S::Response;
    type Error = S::Error;
    type Future = S::Future;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.0.poll_ready(cx)
    }

    fn call(&mut self, req: Request) -> Self::Future {
        self.0.call(drop_null_params(req))
    }
}

fn drop_null_params(req: Request) -> Request {
    if req.params() != Some(&Value::Null) {
        return req;
    }
    let (method, id, _) = req.into_parts();
    let builder = Request::build(method);
    match id {
        Some(id) => builder.id(id).finish(),
        None => builder.finish(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn null_params_are_dropped_and_id_kept() {
        let req = Request::build("shutdown")
            .id(7)
            .params(Value::Null)
            .finish();
        let out = drop_null_params(req);
        assert_eq!(out.method(), "shutdown");
        assert_eq!(out.id(), Some(&7.into()));
        assert_eq!(out.params(), None);
    }

    #[test]
    fn real_params_are_untouched() {
        let req = Request::build("initialize")
            .id(1)
            .params(json!({"capabilities": {}}))
            .finish();
        let out = drop_null_params(req);
        assert_eq!(out.params(), Some(&json!({"capabilities": {}})));
    }

    #[test]
    fn notifications_stay_notifications() {
        let out = drop_null_params(Request::build("exit").params(Value::Null).finish());
        assert_eq!(out.id(), None);
        assert_eq!(out.params(), None);
    }
}
