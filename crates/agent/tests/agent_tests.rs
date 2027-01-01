use agent::popup_runner::{AnnouncementQueue, PopupRunner};
use agent::session::{
    parse_loginctl_sessions, parse_loginctl_show_session, parse_passwd_gecos,
    select_active_graphical_session, SessionInfo,
};
use agent::ws_client::backoff_delay;
use protocol::{AgentToServer, DeliveryStatus, PopupInput, PopupOutput, ReplyType};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};

#[test]
fn test_parse_passwd_gecos() {
    let passwd = "\
root:x:0:0:root:/root:/bin/bash
ogretmen1:x:1001:1001:Ahmet Yılmaz,10-A,555-1234,:/home/ogretmen1:/bin/bash
ogretmen2:x:1002:1002::/home/ogretmen2:/bin/bash
ogretmen3:x:1003:1003:  ,oda2,,:/home/ogretmen3:/bin/bash
";

    assert_eq!(
        parse_passwd_gecos(passwd, "ogretmen1"),
        Some("Ahmet Yılmaz".to_string())
    );
    assert_eq!(
        parse_passwd_gecos(passwd, "ogretmen2"),
        Some("ogretmen2".to_string())
    );
    assert_eq!(
        parse_passwd_gecos(passwd, "ogretmen3"),
        Some("ogretmen3".to_string())
    );
    assert_eq!(parse_passwd_gecos(passwd, "olmayan"), None);
}

#[test]
fn test_parse_loginctl_output() {
    let list_output = "\
     1  1000 etapadmin seat0 tty1
     3  1001 ogretmen1 seat0 tty7
    c2   112 lightdm   seat0
";

    let entries = parse_loginctl_sessions(list_output);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].session_id, "1");
    assert_eq!(entries[0].uid, Some(1000));
    assert_eq!(entries[0].user, "etapadmin");
    assert_eq!(entries[1].session_id, "3");
    assert_eq!(entries[1].user, "ogretmen1");

    let show_tty = "\
Id=1
User=1000
Name=etapadmin
Type=tty
Class=user
Active=no
State=online
LockedHint=no
";

    let show_x11_locked = "\
Id=3
User=1001
Name=ogretmen1
Type=x11
Class=user
Active=yes
State=active
LockedHint=yes
Display=:0
";

    let d1 = parse_loginctl_show_session(show_tty);
    let d2 = parse_loginctl_show_session(show_x11_locked);

    assert_eq!(d2.id, "3");
    assert_eq!(d2.name.as_deref(), Some("ogretmen1"));
    assert_eq!(d2.uid, Some(1001));
    assert_eq!(d2.session_type.as_deref(), Some("x11"));
    assert_eq!(d2.state.as_deref(), Some("active"));
    assert!(d2.active);
    assert!(d2.locked_hint);
    assert_eq!(d2.display.as_deref(), Some(":0"));

    let sessions = [d1, d2.clone()];
    let selected =
        select_active_graphical_session(&sessions).expect("aktif X11 oturumu seçilmeli");
    assert_eq!(selected.id, "3");
    assert!(selected.locked_hint);
}

struct MockPopupRunner {
    call_count: AtomicUsize,
    events: Mutex<Vec<String>>,
    gate_first: Option<Arc<Notify>>,
    first_started: Option<Arc<Notify>>,
}

impl MockPopupRunner {
    fn simple() -> Self {
        Self {
            call_count: AtomicUsize::new(0),
            events: Mutex::new(Vec::new()),
            gate_first: None,
            first_started: None,
        }
    }

    fn with_gate(first_started: Arc<Notify>, gate_first: Arc<Notify>) -> Self {
        Self {
            call_count: AtomicUsize::new(0),
            events: Mutex::new(Vec::new()),
            gate_first: Some(gate_first),
            first_started: Some(first_started),
        }
    }
}

impl PopupRunner for MockPopupRunner {
    fn run(
        &self,
        input: PopupInput,
        _session: SessionInfo,
    ) -> Pin<Box<dyn Future<Output = PopupOutput> + Send + '_>> {
        Box::pin(async move {
            let idx = self.call_count.fetch_add(1, Ordering::SeqCst);
            self.events
                .lock()
                .unwrap()
                .push(format!("start:{}", input.announcement_id));

            if idx == 0 {
                if let Some(ref started) = self.first_started {
                    started.notify_one();
                }
                if let Some(ref gate) = self.gate_first {
                    gate.notified().await;
                }
            }

            self.events
                .lock()
                .unwrap()
                .push(format!("end:{}", input.announcement_id));

            PopupOutput {
                status: DeliveryStatus::Read,
                reply_text: None,
            }
        })
    }
}

fn sample_popup_input(id: &str) -> PopupInput {
    PopupInput {
        announcement_id: id.to_string(),
        body: format!("Duyuru {id}"),
        reply_type: ReplyType::AckOnly,
        important: false,
        quick_replies: vec![],
        timeout_secs: 30,
        audio_player: None,
    }
}

#[tokio::test]
async fn test_announcement_queue_fifo_and_short_circuit() {
    // 1. Kilitli oturumda popup açmadan anında ScreenLocked döner.
    {
        let runner = Arc::new(MockPopupRunner::simple());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let queue = AnnouncementQueue::new(
            runner.clone(),
            || SessionInfo {
                active_user: Some("ogretmen1".to_string()),
                teacher_name: Some("Ahmet Yılmaz".to_string()),
                is_locked: true,
                ..Default::default()
            },
            tx,
        );

        queue.enqueue(sample_popup_input("ann-locked"));
        let msg = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("zaman aşımı olmamalı")
            .expect("sonuç mesajı gelmeli");

        match msg {
            AgentToServer::AnnouncementResult {
                announcement_id,
                status,
                teacher_name,
                ..
            } => {
                assert_eq!(announcement_id, "ann-locked");
                assert_eq!(status, DeliveryStatus::ScreenLocked);
                assert_eq!(teacher_name.as_deref(), Some("Ahmet Yılmaz"));
            }
            other => panic!("Beklenmeyen mesaj: {other:?}"),
        }
        assert_eq!(runner.call_count.load(Ordering::SeqCst), 0);
    }

    // 2. Aktif oturum yokken popup açmadan anında NoActiveSession döner.
    {
        let runner = Arc::new(MockPopupRunner::simple());
        let (tx, mut rx) = mpsc::unbounded_channel();
        let queue = AnnouncementQueue::new(runner.clone(), SessionInfo::default, tx);

        queue.enqueue(sample_popup_input("ann-nosession"));
        let msg = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("zaman aşımı olmamalı")
            .expect("sonuç mesajı gelmeli");

        match msg {
            AgentToServer::AnnouncementResult {
                announcement_id,
                status,
                teacher_name,
                ..
            } => {
                assert_eq!(announcement_id, "ann-nosession");
                assert_eq!(status, DeliveryStatus::NoActiveSession);
                assert_eq!(teacher_name, None);
            }
            other => panic!("Beklenmeyen mesaj: {other:?}"),
        }
        assert_eq!(runner.call_count.load(Ordering::SeqCst), 0);
    }

    // 3. İki duyuru eşzamanlı geldiğinde FIFO sırayla (ilki bitmeden ikincisi başlamadan) işlenir.
    {
        let first_started = Arc::new(Notify::new());
        let gate_first = Arc::new(Notify::new());
        let runner = Arc::new(MockPopupRunner::with_gate(
            first_started.clone(),
            gate_first.clone(),
        ));
        let (tx, mut rx) = mpsc::unbounded_channel();
        let queue = AnnouncementQueue::new(
            runner.clone(),
            || SessionInfo {
                active_user: Some("ogretmen1".to_string()),
                teacher_name: Some("Ahmet Yılmaz".to_string()),
                is_locked: false,
                ..Default::default()
            },
            tx,
        );

        queue.enqueue(sample_popup_input("ann-1"));
        queue.enqueue(sample_popup_input("ann-2"));

        // İlk duyurunun başladığını bekle
        tokio::time::timeout(Duration::from_secs(2), first_started.notified())
            .await
            .expect("ilk popup başlamalı");

        // Kısa bir süre bekle ve ikincisinin henüz başlamadığını doğrula
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(runner.call_count.load(Ordering::SeqCst), 1);

        // İlk duyurunun bitmesine izin ver
        gate_first.notify_one();

        let first_res = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("ilk sonuç gelmeli")
            .expect("kanal açık olmalı");
        let second_res = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("ikinci sonuç gelmeli")
            .expect("kanal açık olmalı");

        match (first_res, second_res) {
            (
                AgentToServer::AnnouncementResult {
                    announcement_id: id1,
                    status: st1,
                    ..
                },
                AgentToServer::AnnouncementResult {
                    announcement_id: id2,
                    status: st2,
                    ..
                },
            ) => {
                assert_eq!(id1, "ann-1");
                assert_eq!(st1, DeliveryStatus::Read);
                assert_eq!(id2, "ann-2");
                assert_eq!(st2, DeliveryStatus::Read);
            }
            other => panic!("Beklenmeyen sonuçlar: {other:?}"),
        }

        let events = runner.events.lock().unwrap().clone();
        assert_eq!(
            events,
            vec!["start:ann-1", "end:ann-1", "start:ann-2", "end:ann-2"]
        );
    }
}

#[test]
fn test_backoff_delay_bounds() {
    let min_bound = Duration::from_secs(1);
    let max_bound = Duration::from_secs(30);

    for attempt in 0..=20 {
        for _ in 0..10 {
            let delay = backoff_delay(attempt);
            assert!(
                delay >= min_bound && delay <= max_bound,
                "attempt={attempt} için backoff {delay:?} [1s, 30s] dışında"
            );
        }
    }

    // Yüksek deneme sayılarında tavan değerine yaklaşmalı (>= 16s)
    let high_attempt_delay = backoff_delay(10);
    assert!(
        high_attempt_delay >= Duration::from_secs(16) && high_attempt_delay <= max_bound,
        "yüksek attempt gecikmesi beklenenden düşük: {high_attempt_delay:?}"
    );
}

#[test]
fn test_detect_session_simulation_flags() {
    use agent::config::AgentConfig;
    use agent::session::detect_session;
    use std::path::PathBuf;

    let base_config = AgentConfig {
        server_url: "ws://127.0.0.1:8080/ws/agent".to_string(),
        token: "dev-token".to_string(),
        board_id: "board-1".to_string(),
        board_name: "10-A".to_string(),
        hostname: "etap-10a".to_string(),
        teacher_name_override: Some("Fatma Kaya".to_string()),
        popup_bin: PathBuf::from("popup"),
        simulate_locked: false,
        simulate_no_session: false,
        vnc_addr: "127.0.0.1:5900".to_string(),
    };

    let no_session_cfg = AgentConfig {
        simulate_no_session: true,
        ..base_config.clone()
    };
    let no_session = detect_session(&no_session_cfg);
    assert_eq!(no_session.active_user, None);
    assert_eq!(no_session.teacher_name, None);
    assert!(!no_session.is_locked);

    let locked_cfg = AgentConfig {
        simulate_locked: true,
        ..base_config
    };
    let locked = detect_session(&locked_cfg);
    assert!(locked.is_locked);
    if locked.active_user.is_some() {
        assert_eq!(locked.teacher_name.as_deref(), Some("Fatma Kaya"));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn test_process_popup_runner_drains_large_stderr_without_deadlock() {
    use agent::popup_runner::ProcessPopupRunner;
    use std::os::unix::fs::PermissionsExt;

    let script_path = std::env::temp_dir().join(format!(
        "etap-mys-stderr-test-{}.sh",
        std::process::id()
    ));
    let script_content = "\
#!/bin/sh
cat >/dev/null
head -c 262144 /dev/zero | tr '\\0' 'E' >&2
printf '{\"status\":\"Read\",\"reply_text\":null}'
";
    std::fs::write(&script_path, script_content).expect("test betiği yazılmalı");
    let mut perms = std::fs::metadata(&script_path)
        .expect("metadata okunmalı")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).expect("çalıştırma izni verilmeli");

    let runner = ProcessPopupRunner::new(script_path.clone());
    let input = PopupInput {
        announcement_id: "ann-stderr".to_string(),
        body: "Test".to_string(),
        reply_type: ReplyType::AckOnly,
        important: false,
        quick_replies: vec![],
        timeout_secs: 2,
        audio_player: None,
    };

    let output = tokio::time::timeout(
        Duration::from_secs(5),
        runner.run(input, SessionInfo::default()),
    )
    .await
    .expect("büyük stderr çıktısı deadlock oluşturmamalı");

    let _ = std::fs::remove_file(&script_path);
    assert_eq!(output.status, DeliveryStatus::Read);
    assert_eq!(output.reply_text, None);
}

#[cfg(unix)]
#[tokio::test]
async fn test_process_popup_runner_does_not_leak_agent_token() {
    use agent::popup_runner::ProcessPopupRunner;
    use std::os::unix::fs::PermissionsExt;

    std::env::set_var("AGENT_TOKEN", "super-secret-agent-token-do-not-leak");
    std::env::set_var("ETAP_UNRELATED_SECRET", "should-also-not-leak");

    let script_path = std::env::temp_dir().join(format!(
        "etap-mys-env-leak-test-{}.sh",
        std::process::id()
    ));
    let script_content = "\
#!/bin/sh
cat >/dev/null
if [ -n \"$AGENT_TOKEN\" ] || [ -n \"$ETAP_UNRELATED_SECRET\" ]; then
    printf '{\"status\":\"Dismissed\",\"reply_text\":\"LEAKED:%s:%s\"}' \"$AGENT_TOKEN\" \"$ETAP_UNRELATED_SECRET\"
else
    printf '{\"status\":\"Read\",\"reply_text\":null}'
fi
";
    std::fs::write(&script_path, script_content).expect("test betiği yazılmalı");
    let mut perms = std::fs::metadata(&script_path)
        .expect("metadata okunmalı")
        .permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).expect("çalıştırma izni verilmeli");

    let runner = ProcessPopupRunner::new(script_path.clone());
    let input = PopupInput {
        announcement_id: "ann-env-check".to_string(),
        body: "Test".to_string(),
        reply_type: ReplyType::AckOnly,
        important: false,
        quick_replies: vec![],
        timeout_secs: 2,
        audio_player: None,
    };

    let output = tokio::time::timeout(
        Duration::from_secs(5),
        runner.run(input, SessionInfo::default()),
    )
    .await
    .expect("popup zaman aşımına uğramamalı");

    let _ = std::fs::remove_file(&script_path);
    std::env::remove_var("AGENT_TOKEN");
    std::env::remove_var("ETAP_UNRELATED_SECRET");

    assert_eq!(
        output.status,
        DeliveryStatus::Read,
        "AGENT_TOKEN veya diğer gizli ortam değişkenleri popup sürecine sızmamalı: {:?}",
        output.reply_text
    );
    assert_eq!(output.reply_text, None);
}
