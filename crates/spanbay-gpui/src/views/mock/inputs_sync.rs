//! Two-way sync between `MockView.draft` and its input widgets: snapshot before a switch or
//! save, hydrate after a selection change.

use gpui_kit::{Context, Window};

use super::state::MockView;

impl MockView {
    /// Snapshots all active text/code widgets back into `self.draft` before switching selection or saving.
    pub fn snapshot_inputs(&mut self, cx: &Context<Self>) {
        if self.syncing {
            return;
        }
        let srv_name = self.srv_name_input.read(cx).value().to_string();
        let srv_port = self.srv_port_input.read(cx).value().to_string();
        let srv_prefix = self.srv_prefix_input.read(cx).value().to_string();
        let srv_latency = self.srv_latency_input.read(cx).value().to_string();
        let proxy_url = self.proxy_url_input.read(cx).value().to_string();
        let route_path = self.route_path_input.read(cx).value().to_string();
        let route_desc = self.route_desc_input.read(cx).value().to_string();
        let route_crud_id = self.route_crud_id_input.read(cx).value().to_string();
        let resp_label = self.resp_label_input.read(cx).value().to_string();
        let resp_status = self.resp_status_input.read(cx).value().to_string();
        let resp_latency = self.resp_latency_input.read(cx).value().to_string();
        let resp_body = self.resp_body_editor.read(cx).value().to_string();
        let resp_file = self.resp_file_input.read(cx).value().to_string();
        let stream_interval = self.stream_interval_input.read(cx).value().to_string();
        let bucket_name = self.bucket_name_input.read(cx).value().to_string();
        let bucket_doc = self.bucket_doc_input.read(cx).value().to_string();
        let bucket_json = self.bucket_json_editor.read(cx).value().to_string();
        let cb_name = self.cb_name_input.read(cx).value().to_string();
        let cb_url = self.cb_url_input.read(cx).value().to_string();
        let cb_delay = self.cb_delay_input.read(cx).value().to_string();
        let cb_body = self.cb_body_editor.read(cx).value().to_string();

        let sel_route = self.selected_route_id.clone();
        let sel_resp = self.selected_response_id.clone();
        let sel_bucket = self.selected_bucket_id.clone();
        let sel_cb = self.selected_callback_id.clone();

        let Some(srv) = self.draft.as_mut() else {
            return;
        };
        if !srv_name.trim().is_empty() {
            srv.name = srv_name;
        }
        if let Ok(port) = srv_port.trim().parse::<u16>()
            && port > 0
        {
            srv.port = port;
        }
        srv.endpoint_prefix = srv_prefix;
        if let Ok(lat) = srv_latency.trim().parse::<u64>() {
            srv.latency_ms = lat;
        }
        srv.proxy_base_url = proxy_url;

        if let Some(rid) = sel_route
            && let Some(route) = srv.routes.iter_mut().find(|r| r.id == rid)
        {
            route.path = route_path;
            route.description = route_desc;
            if !route_crud_id.trim().is_empty() {
                route.crud_id_key = route_crud_id;
            }
            if let Some(respid) = sel_resp
                && let Some(resp) = route.responses.iter_mut().find(|x| x.id == respid)
            {
                resp.label = resp_label;
                if let Ok(code) = resp_status.trim().parse::<u16>()
                    && (100..=599).contains(&code)
                {
                    resp.status_code = code;
                }
                if let Ok(lat) = resp_latency.trim().parse::<u64>() {
                    resp.latency_ms = lat;
                }
                if resp.body_source
                    == Some(spanbay_desktop::core::model::items::MockBodySource::File)
                {
                    resp.body = resp_file;
                } else if resp.stream.is_none() {
                    resp.body = resp_body;
                }
                if let Some(stream) = resp.stream.as_mut()
                    && let Ok(ms) = stream_interval.trim().parse::<u64>()
                {
                    stream.interval_ms = ms;
                }
            }
        }

        if let Some(bid) = sel_bucket
            && let Some(bucket) = srv.data_buckets.iter_mut().find(|b| b.id == bid)
        {
            bucket.name = bucket_name;
            bucket.documentation = bucket_doc;
            bucket.value_json = bucket_json;
        }

        if let Some(cid) = sel_cb
            && let Some(cb) = srv.callbacks.iter_mut().find(|c| c.id == cid)
        {
            cb.name = cb_name;
            cb.url = cb_url;
            if let Ok(d) = cb_delay.trim().parse::<u64>() {
                cb.delay_ms = d;
            }
            cb.body = cb_body;
        }
    }

    /// Hydrates all shared input/editor widgets from the currently selected draft entities.
    pub fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pending_sync = false;
        self.normalize_sub_selections();
        let Some(srv) = self.draft.clone() else {
            return;
        };
        let route = self
            .selected_route_id
            .as_deref()
            .and_then(|id| srv.routes.iter().find(|r| r.id == id))
            .cloned();
        let resp = route.as_ref().and_then(|r| {
            self.selected_response_id
                .as_deref()
                .and_then(|id| r.responses.iter().find(|x| x.id == id))
                .cloned()
        });
        let bucket = self
            .selected_bucket_id
            .as_deref()
            .and_then(|id| srv.data_buckets.iter().find(|b| b.id == id))
            .cloned();
        let cb = self
            .selected_callback_id
            .as_deref()
            .and_then(|id| srv.callbacks.iter().find(|c| c.id == id))
            .cloned();

        self.syncing = true;
        self.srv_name_input
            .update(cx, |s, cx| s.set_value(srv.name, window, cx));
        self.srv_port_input
            .update(cx, |s, cx| s.set_value(srv.port.to_string(), window, cx));
        self.srv_prefix_input
            .update(cx, |s, cx| s.set_value(srv.endpoint_prefix, window, cx));
        self.srv_latency_input.update(cx, |s, cx| {
            s.set_value(srv.latency_ms.to_string(), window, cx)
        });
        self.proxy_url_input
            .update(cx, |s, cx| s.set_value(srv.proxy_base_url, window, cx));

        if let Some(r) = route {
            self.route_path_input
                .update(cx, |s, cx| s.set_value(r.path, window, cx));
            self.route_desc_input
                .update(cx, |s, cx| s.set_value(r.description, window, cx));
            self.route_crud_id_input
                .update(cx, |s, cx| s.set_value(r.crud_id_key, window, cx));
        }
        if let Some(rp) = resp {
            self.resp_label_input
                .update(cx, |s, cx| s.set_value(rp.label, window, cx));
            self.resp_status_input.update(cx, |s, cx| {
                s.set_value(rp.status_code.to_string(), window, cx)
            });
            self.resp_latency_input.update(cx, |s, cx| {
                s.set_value(rp.latency_ms.to_string(), window, cx)
            });
            let is_file =
                rp.body_source == Some(spanbay_desktop::core::model::items::MockBodySource::File);
            self.resp_file_input.update(cx, |s, cx| {
                s.set_value(
                    if is_file {
                        rp.body.clone()
                    } else {
                        String::new()
                    },
                    window,
                    cx,
                );
            });
            let body_for_editor = if is_file { String::new() } else { rp.body };
            self.refresh_resp_body_json(&body_for_editor);
            self.resp_body_editor.update(cx, |s, cx| {
                s.set_value(body_for_editor, window, cx);
            });
            let interval = rp
                .stream
                .as_ref()
                .map_or(200, |st| st.interval_ms)
                .to_string();
            self.stream_interval_input
                .update(cx, |s, cx| s.set_value(interval, window, cx));
        }
        if let Some(b) = bucket {
            self.bucket_name_input
                .update(cx, |s, cx| s.set_value(b.name, window, cx));
            self.bucket_doc_input
                .update(cx, |s, cx| s.set_value(b.documentation, window, cx));
            self.bucket_json_editor
                .update(cx, |s, cx| s.set_value(b.value_json, window, cx));
        }
        if let Some(c) = cb {
            self.cb_name_input
                .update(cx, |s, cx| s.set_value(c.name, window, cx));
            self.cb_url_input
                .update(cx, |s, cx| s.set_value(c.url, window, cx));
            self.cb_delay_input
                .update(cx, |s, cx| s.set_value(c.delay_ms.to_string(), window, cx));
            self.cb_body_editor
                .update(cx, |s, cx| s.set_value(c.body, window, cx));
        }
        self.syncing = false;
    }
}
