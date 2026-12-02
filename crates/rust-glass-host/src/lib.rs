#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_tx_writes_protocol_lines() {
        let (tx, sink) = SceneTx::for_test();
        tx.emit("save", serde_json::json!({"volume": 0.5}));
        tx.error("boom");
        let text = String::from_utf8(sink.lock().unwrap().clone()).unwrap();
        let mut lines = text.lines();
        let first = lines.next().unwrap();
        assert!(first.contains("\"type\":\"event\""), "{first}");
        assert!(first.contains("\"name\":\"save\""), "{first}");
        let second = lines.next().unwrap();
        assert!(second.contains("\"type\":\"error\""), "{second}");
        assert!(second.contains("boom"), "{second}");
        assert!(lines.next().is_none());
    }

    struct Dummy;
    impl rust_glass::App for Dummy {
        fn update(&mut self, _ctx: &mut rust_glass::Context, _info: &rust_glass::FrameInfo) {}
    }
    impl Scene for Dummy {}

    #[test]
    fn registry_stores_factories() {
        let host = Host::new().scene("a", |_init| Dummy).scene("b", |_init| Dummy);
        assert!(host.scene_names().contains(&"a".to_string()));
        assert!(host.scene_names().contains(&"b".to_string()));
        assert_eq!(host.scene_names().len(), 2);
    }

    #[test]
    fn scene_default_options_exist() {
        let d = Dummy;
        let o = d.options();
        assert!(o.visible);
    }
}
