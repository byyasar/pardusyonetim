//! SQLite veritabanı katmanı ve migration yönetimi.

use chrono::Utc;
use protocol::{
    AnnouncementSummary, BoardGroup, BoardSummary, DeliveryRecord, DeliveryStatus, ProtocolError,
    ReplyType, DEFAULT_QUICK_REPLIES, MAX_ANNOUNCEMENT_CHARS,
};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{FromRow, SqlitePool};
use std::str::FromStr;
use std::time::Duration;
use uuid::Uuid;

const SETTINGS_KEY_QUICK_REPLIES: &str = "quick_replies";

/// Veritabanı katmanı hata türleri.
#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("Veritabanı hatası: {0}")]
    Sqlx(#[from] sqlx::Error),
    #[error("Veritabanı migration hatası: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),
    #[error("JSON serileştirme hatası: {0}")]
    Json(#[from] serde_json::Error),
    #[error("Protokol ayrıştırma hatası: {0}")]
    Protocol(#[from] ProtocolError),
}

/// SQLite bağlantı havuzunu sarmalayan depo (repository) yapısı.
#[derive(Debug, Clone)]
pub struct Db {
    pool: SqlitePool,
}

#[derive(Debug, FromRow)]
struct BoardRow {
    id: String,
    name: String,
    hostname: String,
    ip: String,
    active_user: Option<String>,
    is_locked: bool,
    online: bool,
    agent_version: String,
    group_id: Option<String>,
    group_name: Option<String>,
    group_color: Option<String>,
    last_seen_at: String,
    created_at: String,
}

impl From<BoardRow> for BoardSummary {
    fn from(row: BoardRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            hostname: row.hostname,
            ip: row.ip,
            active_user: row.active_user,
            is_locked: row.is_locked,
            online: row.online,
            agent_version: row.agent_version,
            group_id: row.group_id,
            group_name: row.group_name,
            group_color: row.group_color,
            last_seen_at: row.last_seen_at,
            created_at: row.created_at,
        }
    }
}

#[derive(Debug, FromRow)]
struct GroupRow {
    id: String,
    name: String,
    color: String,
    created_at: String,
}

impl From<GroupRow> for BoardGroup {
    fn from(row: GroupRow) -> Self {
        Self {
            id: row.id,
            name: row.name,
            color: row.color,
            created_at: row.created_at,
        }
    }
}

#[derive(Debug, FromRow)]
struct AnnouncementRow {
    id: String,
    body: String,
    reply_type: String,
    important: bool,
    quick_replies_json: String,
    timeout_secs: i64,
    created_by: String,
    created_at: String,
}

impl TryFrom<AnnouncementRow> for AnnouncementSummary {
    type Error = DbError;

    fn try_from(row: AnnouncementRow) -> Result<Self, Self::Error> {
        let reply_type = ReplyType::from_str(&row.reply_type)?;
        let quick_replies: Vec<String> = serde_json::from_str(&row.quick_replies_json)?;
        Ok(Self {
            id: row.id,
            body: row.body,
            reply_type,
            important: row.important,
            quick_replies,
            timeout_secs: row.timeout_secs.max(0) as u32,
            created_by: row.created_by,
            created_at: row.created_at,
        })
    }
}

#[derive(Debug, FromRow)]
struct DeliveryRow {
    announcement_id: String,
    board_id: String,
    board_name_snapshot: String,
    teacher_name: Option<String>,
    status: String,
    reply_text: Option<String>,
    sent_at: String,
    updated_at: String,
}

impl TryFrom<DeliveryRow> for DeliveryRecord {
    type Error = DbError;

    fn try_from(row: DeliveryRow) -> Result<Self, Self::Error> {
        let status = DeliveryStatus::from_str(&row.status)?;
        Ok(Self {
            announcement_id: row.announcement_id,
            board_id: row.board_id,
            board_name_snapshot: row.board_name_snapshot,
            teacher_name: row.teacher_name,
            status,
            reply_text: row.reply_text,
            sent_at: row.sent_at,
            updated_at: row.updated_at,
        })
    }
}

impl Db {
    /// Veritabanına bağlanır, yabancı anahtar desteğini açar ve migration'ları çalıştırır.
    pub async fn connect(database_url: &str) -> Result<Self, DbError> {
        let is_memory = database_url == ":memory:"
            || database_url.starts_with("sqlite::memory:")
            || database_url.contains("mode=memory");

        let mut options = SqliteConnectOptions::from_str(database_url)?
            .create_if_missing(true)
            .foreign_keys(true);

        if !is_memory {
            options = options
                .journal_mode(SqliteJournalMode::Wal)
                .busy_timeout(Duration::from_secs(5));
        }

        let max_connections = if is_memory { 1 } else { 5 };

        let pool = SqlitePoolOptions::new()
            .max_connections(max_connections)
            .connect_with(options)
            .await?;

        sqlx::migrate!("./migrations").run(&pool).await?;

        Ok(Self { pool })
    }

    /// Tahta ajanının ilk veya tekrar kaydını işler.
    /// İlk kayıtta `board_name` atanır; mevcut tahtada yönetici tarafından değiştirilmiş `name` korunur.
    #[allow(clippy::too_many_arguments)]
    pub async fn upsert_board_on_register(
        &self,
        board_id: &str,
        board_name: &str,
        hostname: &str,
        ip: &str,
        active_user: Option<&str>,
        is_locked: bool,
        agent_version: &str,
    ) -> Result<BoardSummary, DbError> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            r#"
            INSERT INTO boards (
                id, name, hostname, ip, active_user, is_locked, online, agent_version, last_seen_at, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, 1, ?7, ?8, ?8)
            ON CONFLICT(id) DO UPDATE SET
                hostname = excluded.hostname,
                ip = excluded.ip,
                active_user = excluded.active_user,
                is_locked = excluded.is_locked,
                online = 1,
                agent_version = excluded.agent_version,
                last_seen_at = excluded.last_seen_at
            "#,
        )
        .bind(board_id)
        .bind(board_name)
        .bind(hostname)
        .bind(ip)
        .bind(active_user)
        .bind(is_locked)
        .bind(agent_version)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        self.get_board(board_id)
            .await?
            .ok_or_else(|| DbError::Sqlx(sqlx::Error::RowNotFound))
    }

    /// Tahtadan gelen heartbeat bilgisiyle aktif kullanıcı, kilit ve son görülme bilgisini günceller.
    pub async fn update_board_heartbeat(
        &self,
        board_id: &str,
        active_user: Option<&str>,
        is_locked: bool,
    ) -> Result<Option<BoardSummary>, DbError> {
        let now = Utc::now().to_rfc3339();
        let result = sqlx::query(
            r#"
            UPDATE boards
            SET active_user = ?1, is_locked = ?2, online = 1, last_seen_at = ?3
            WHERE id = ?4
            "#,
        )
        .bind(active_user)
        .bind(is_locked)
        .bind(&now)
        .bind(board_id)
        .execute(&self.pool)
        .await?;

        if result.rows_affected() == 0 {
            return Ok(None);
        }

        self.get_board(board_id).await
    }

    /// Belirtilen tahtayı çevrimdışı olarak işaretler.
    pub async fn set_board_offline(&self, board_id: &str) -> Result<Option<BoardSummary>, DbError> {
        let result = sqlx::query("UPDATE boards SET online = 0 WHERE id = ?1")
            .bind(board_id)
            .execute(&self.pool)
            .await?;

        if result.rows_affected() == 0 {
            return Ok(None);
        }

        self.get_board(board_id).await
    }

    /// Sunucu başlangıcında tüm tahtaları çevrimdışı olarak işaretler.
    pub async fn set_all_boards_offline(&self) -> Result<(), DbError> {
        sqlx::query("UPDATE boards SET online = 0")
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Tüm tahtaları çevrimiçi olanlar üstte, isme göre artan sırada listeler.
    pub async fn list_boards(&self) -> Result<Vec<BoardSummary>, DbError> {
        let rows = sqlx::query_as::<_, BoardRow>(
            r#"
            SELECT
                b.id, b.name, b.hostname, b.ip, b.active_user, b.is_locked, b.online,
                b.agent_version, b.group_id, g.name AS group_name, g.color AS group_color,
                b.last_seen_at, b.created_at
            FROM boards b
            LEFT JOIN board_groups g ON g.id = b.group_id
            ORDER BY b.online DESC, b.name ASC, b.id ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        Ok(rows.into_iter().map(BoardSummary::from).collect())
    }

    /// Kimliğe göre tek bir tahta kaydını getirir.
    pub async fn get_board(&self, board_id: &str) -> Result<Option<BoardSummary>, DbError> {
        let row = sqlx::query_as::<_, BoardRow>(
            r#"
            SELECT
                b.id, b.name, b.hostname, b.ip, b.active_user, b.is_locked, b.online,
                b.agent_version, b.group_id, g.name AS group_name, g.color AS group_color,
                b.last_seen_at, b.created_at
            FROM boards b
            LEFT JOIN board_groups g ON g.id = b.group_id
            WHERE b.id = ?1
            "#,
        )
        .bind(board_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(BoardSummary::from))
    }

    /// Tüm bilgisayar gruplarını alfabetik sırada döndürür.
    pub async fn list_groups(&self) -> Result<Vec<BoardGroup>, DbError> {
        let rows = sqlx::query_as::<_, GroupRow>(
            r#"
            SELECT id, name, color, created_at
            FROM board_groups
            ORDER BY name COLLATE NOCASE ASC
            "#,
        )
        .fetch_all(&self.pool)
        .await?;

        Ok(rows.into_iter().map(BoardGroup::from).collect())
    }

    /// Yeni bilgisayar grubu oluşturur.
    pub async fn create_group(&self, name: &str, color: &str) -> Result<BoardGroup, DbError> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            r#"
            INSERT INTO board_groups (id, name, color, created_at)
            VALUES (?1, ?2, ?3, ?4)
            "#,
        )
        .bind(&id)
        .bind(name)
        .bind(color)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        Ok(BoardGroup {
            id,
            name: name.to_string(),
            color: color.to_string(),
            created_at: now,
        })
    }

    /// Mevcut bilgisayar grubunun adını ve rengini günceller.
    pub async fn update_group(
        &self,
        group_id: &str,
        name: &str,
        color: &str,
    ) -> Result<Option<BoardGroup>, DbError> {
        let result = sqlx::query("UPDATE board_groups SET name = ?1, color = ?2 WHERE id = ?3")
            .bind(name)
            .bind(color)
            .bind(group_id)
            .execute(&self.pool)
            .await?;

        if result.rows_affected() == 0 {
            return Ok(None);
        }

        let row = sqlx::query_as::<_, GroupRow>(
            "SELECT id, name, color, created_at FROM board_groups WHERE id = ?1",
        )
        .bind(group_id)
        .fetch_optional(&self.pool)
        .await?;

        Ok(row.map(BoardGroup::from))
    }

    /// Grubu siler ve önceden bu grupta olan tahta kimliklerini döndürür (tahtalar Grupsuz olur).
    pub async fn delete_group(&self, group_id: &str) -> Result<Option<Vec<String>>, DbError> {
        let affected: Vec<String> =
            sqlx::query_scalar("SELECT id FROM boards WHERE group_id = ?1")
                .bind(group_id)
                .fetch_all(&self.pool)
                .await?;

        let result = sqlx::query("DELETE FROM board_groups WHERE id = ?1")
            .bind(group_id)
            .execute(&self.pool)
            .await?;

        if result.rows_affected() == 0 {
            return Ok(None);
        }
        Ok(Some(affected))
    }

    /// Bir grubun üyesi olan tahta kimliklerini döndürür.
    pub async fn list_board_ids_in_group(&self, group_id: &str) -> Result<Vec<String>, DbError> {
        let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM boards WHERE group_id = ?1")
            .bind(group_id)
            .fetch_all(&self.pool)
            .await?;
        Ok(ids)
    }

    /// Tek bir tahtayı belirtilen gruba atar (`None` ise gruptan çıkarır).
    pub async fn set_board_group(
        &self,
        board_id: &str,
        group_id: Option<&str>,
    ) -> Result<Option<BoardSummary>, DbError> {
        let result = sqlx::query("UPDATE boards SET group_id = ?1 WHERE id = ?2")
            .bind(group_id)
            .bind(board_id)
            .execute(&self.pool)
            .await?;

        if result.rows_affected() == 0 {
            return Ok(None);
        }
        self.get_board(board_id).await
    }

    /// Birden fazla tahtayı topluca belirtilen gruba atar.
    pub async fn assign_boards_to_group(
        &self,
        board_ids: &[String],
        group_id: Option<&str>,
    ) -> Result<Vec<BoardSummary>, DbError> {
        let mut updated = Vec::new();
        for board_id in board_ids {
            if let Some(board) = self.set_board_group(board_id, group_id).await? {
                updated.push(board);
            }
        }
        Ok(updated)
    }

    /// Yönetici tarafından tahta adını günceller.
    pub async fn rename_board(
        &self,
        board_id: &str,
        new_name: &str,
    ) -> Result<Option<BoardSummary>, DbError> {
        let result = sqlx::query("UPDATE boards SET name = ?1 WHERE id = ?2")
            .bind(new_name)
            .bind(board_id)
            .execute(&self.pool)
            .await?;

        if result.rows_affected() == 0 {
            return Ok(None);
        }

        self.get_board(board_id).await
    }

    /// Tahtayı `boards` tablosundan siler; geçmiş `deliveries` kayıtları korunur.
    pub async fn delete_board(&self, board_id: &str) -> Result<bool, DbError> {
        let result = sqlx::query("DELETE FROM boards WHERE id = ?1")
            .bind(board_id)
            .execute(&self.pool)
            .await?;

        Ok(result.rows_affected() > 0)
    }

    /// Gönderilen duyuruyu ve ona bağlı teslimat kayıtlarını kalıcı olarak siler.
    pub async fn delete_announcement(&self, announcement_id: &str) -> Result<bool, DbError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM deliveries WHERE announcement_id = ?1")
            .bind(announcement_id)
            .execute(&mut *tx)
            .await?;
        let result = sqlx::query("DELETE FROM announcements WHERE id = ?1")
            .bind(announcement_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(result.rows_affected() > 0)
    }

    /// Yeni duyuru ve hedef tahtalar için teslimat kayıtlarını varsayılan süreyle oluşturur.
    pub async fn create_announcement(
        &self,
        body: &str,
        reply_type: ReplyType,
        important: bool,
        quick_replies: &[String],
        created_by: &str,
        targets: &[(String, bool)],
    ) -> Result<(AnnouncementSummary, Vec<DeliveryRecord>), DbError> {
        self.create_announcement_with_timeout(
            body,
            reply_type,
            important,
            quick_replies,
            reply_type.default_timeout_secs(),
            created_by,
            targets,
        )
        .await
    }

    /// Yeni duyuru ve hedef tahtalar için teslimat kayıtlarını belirtilen süreyle (`0` = süresiz) oluşturur.
    #[allow(clippy::too_many_arguments)]
    pub async fn create_announcement_with_timeout(
        &self,
        body: &str,
        reply_type: ReplyType,
        important: bool,
        quick_replies: &[String],
        timeout_secs: u32,
        created_by: &str,
        targets: &[(String, bool)],
    ) -> Result<(AnnouncementSummary, Vec<DeliveryRecord>), DbError> {
        let id = Uuid::new_v4().to_string();
        let now = Utc::now().to_rfc3339();
        let quick_replies_json = serde_json::to_string(quick_replies)?;

        let mut tx = self.pool.begin().await?;

        sqlx::query(
            r#"
            INSERT INTO announcements (
                id, body, reply_type, important, quick_replies_json, timeout_secs, created_by, created_at
            )
            VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            "#,
        )
        .bind(&id)
        .bind(body)
        .bind(reply_type.as_str())
        .bind(important)
        .bind(&quick_replies_json)
        .bind(timeout_secs as i64)
        .bind(created_by)
        .bind(&now)
        .execute(&mut *tx)
        .await?;

        let mut deliveries = Vec::with_capacity(targets.len());
        for (board_id, is_online) in targets {
            let board_name: Option<String> =
                sqlx::query_scalar("SELECT name FROM boards WHERE id = ?1")
                    .bind(board_id)
                    .fetch_optional(&mut *tx)
                    .await?;
            let board_name_snapshot = board_name.unwrap_or_else(|| board_id.clone());
            let status = if *is_online {
                DeliveryStatus::Pending
            } else {
                DeliveryStatus::Unreachable
            };

            sqlx::query(
                r#"
                INSERT INTO deliveries (
                    announcement_id, board_id, board_name_snapshot, teacher_name,
                    status, reply_text, sent_at, updated_at
                )
                VALUES (?1, ?2, ?3, NULL, ?4, NULL, ?5, ?5)
                "#,
            )
            .bind(&id)
            .bind(board_id)
            .bind(&board_name_snapshot)
            .bind(status.as_str())
            .bind(&now)
            .execute(&mut *tx)
            .await?;

            deliveries.push(DeliveryRecord {
                announcement_id: id.clone(),
                board_id: board_id.clone(),
                board_name_snapshot,
                teacher_name: None,
                status,
                reply_text: None,
                sent_at: now.clone(),
                updated_at: now.clone(),
            });
        }

        tx.commit().await?;

        let summary = AnnouncementSummary {
            id,
            body: body.to_string(),
            reply_type,
            important,
            quick_replies: quick_replies.to_vec(),
            timeout_secs,
            created_by: created_by.to_string(),
            created_at: now,
        };

        Ok((summary, deliveries))
    }

    /// En son oluşturulan duyuruları yeniden eskiye doğru listeler.
    pub async fn list_announcements(&self, limit: i64) -> Result<Vec<AnnouncementSummary>, DbError> {
        let rows = sqlx::query_as::<_, AnnouncementRow>(
            r#"
            SELECT id, body, reply_type, important, quick_replies_json, timeout_secs, created_by, created_at
            FROM announcements
            ORDER BY created_at DESC, rowid DESC
            LIMIT ?1
            "#,
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        rows.into_iter().map(AnnouncementSummary::try_from).collect()
    }

    /// Bir duyuruyu ve tüm tahta teslimat kayıtlarını getirir.
    pub async fn get_announcement_with_deliveries(
        &self,
        announcement_id: &str,
    ) -> Result<Option<(AnnouncementSummary, Vec<DeliveryRecord>)>, DbError> {
        let ann_row = sqlx::query_as::<_, AnnouncementRow>(
            r#"
            SELECT id, body, reply_type, important, quick_replies_json, timeout_secs, created_by, created_at
            FROM announcements
            WHERE id = ?1
            "#,
        )
        .bind(announcement_id)
        .fetch_optional(&self.pool)
        .await?;

        let Some(ann_row) = ann_row else {
            return Ok(None);
        };
        let summary = AnnouncementSummary::try_from(ann_row)?;

        let delivery_rows = sqlx::query_as::<_, DeliveryRow>(
            r#"
            SELECT announcement_id, board_id, board_name_snapshot, teacher_name,
                   status, reply_text, sent_at, updated_at
            FROM deliveries
            WHERE announcement_id = ?1
            ORDER BY board_name_snapshot ASC, board_id ASC
            "#,
        )
        .bind(announcement_id)
        .fetch_all(&self.pool)
        .await?;

        let deliveries = delivery_rows
            .into_iter()
            .map(DeliveryRecord::try_from)
            .collect::<Result<Vec<_>, _>>()?;

        Ok(Some((summary, deliveries)))
    }

    /// Tahta ajanından gelen duyuru sonucunu kaydeder.
    pub async fn update_delivery_result(
        &self,
        announcement_id: &str,
        board_id: &str,
        status: DeliveryStatus,
        reply_text: Option<&str>,
        teacher_name: Option<&str>,
        responded_at: &str,
    ) -> Result<Option<DeliveryRecord>, DbError> {
        let clamped_reply: Option<String> = reply_text.map(|text| {
            if text.chars().count() > MAX_ANNOUNCEMENT_CHARS {
                text.chars().take(MAX_ANNOUNCEMENT_CHARS).collect()
            } else {
                text.to_string()
            }
        });

        let result = sqlx::query(
            r#"
            UPDATE deliveries
            SET status = ?1, reply_text = ?2, teacher_name = ?3, updated_at = ?4
            WHERE announcement_id = ?5 AND board_id = ?6
            "#,
        )
        .bind(status.as_str())
        .bind(clamped_reply.as_deref())
        .bind(teacher_name)
        .bind(responded_at)
        .bind(announcement_id)
        .bind(board_id)
        .execute(&self.pool)
        .await?;

        if result.rows_affected() == 0 {
            return Ok(None);
        }

        let row = sqlx::query_as::<_, DeliveryRow>(
            r#"
            SELECT announcement_id, board_id, board_name_snapshot, teacher_name,
                   status, reply_text, sent_at, updated_at
            FROM deliveries
            WHERE announcement_id = ?1 AND board_id = ?2
            "#,
        )
        .bind(announcement_id)
        .bind(board_id)
        .fetch_optional(&self.pool)
        .await?;

        row.map(DeliveryRecord::try_from).transpose()
    }

    /// Sadece `Unreachable` durumundaki ve şu an çevrimiçi olan tahtaları tekrar gönderim için `Pending` yapar.
    pub async fn mark_unreachable_for_retry(
        &self,
        announcement_id: &str,
        online_board_ids: &[String],
    ) -> Result<Vec<DeliveryRecord>, DbError> {
        if online_board_ids.is_empty() {
            return Ok(Vec::new());
        }

        let now = Utc::now().to_rfc3339();
        let mut tx = self.pool.begin().await?;
        let mut updated = Vec::new();

        for board_id in online_board_ids {
            let result = sqlx::query(
                r#"
                UPDATE deliveries
                SET status = ?1, updated_at = ?2
                WHERE announcement_id = ?3 AND board_id = ?4 AND status = ?5
                "#,
            )
            .bind(DeliveryStatus::Pending.as_str())
            .bind(&now)
            .bind(announcement_id)
            .bind(board_id)
            .bind(DeliveryStatus::Unreachable.as_str())
            .execute(&mut *tx)
            .await?;

            if result.rows_affected() > 0 {
                let row = sqlx::query_as::<_, DeliveryRow>(
                    r#"
                    SELECT announcement_id, board_id, board_name_snapshot, teacher_name,
                           status, reply_text, sent_at, updated_at
                    FROM deliveries
                    WHERE announcement_id = ?1 AND board_id = ?2
                    "#,
                )
                .bind(announcement_id)
                .bind(board_id)
                .fetch_one(&mut *tx)
                .await?;
                updated.push(DeliveryRecord::try_from(row)?);
            }
        }

        tx.commit().await?;
        Ok(updated)
    }

    /// En son kullanılan benzersiz duyuru metinlerini yeniden eskiye doğru döndürür.
    pub async fn list_recent_unique_messages(&self, limit: i64) -> Result<Vec<String>, DbError> {
        let rows: Vec<String> = sqlx::query_scalar(
            r#"
            SELECT body
            FROM announcements
            GROUP BY body
            ORDER BY MAX(created_at) DESC, MAX(rowid) DESC
            LIMIT ?1
            "#,
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await?;

        Ok(rows)
    }

    /// Kayıtlı varsayılan hızlı cevap listesini döndürür.
    pub async fn get_quick_replies(&self) -> Result<Vec<String>, DbError> {
        let value_json: Option<String> =
            sqlx::query_scalar("SELECT value_json FROM settings WHERE key = ?1")
                .bind(SETTINGS_KEY_QUICK_REPLIES)
                .fetch_optional(&self.pool)
                .await?;

        match value_json {
            Some(json) => Ok(serde_json::from_str(&json)?),
            None => Ok(DEFAULT_QUICK_REPLIES
                .iter()
                .map(|s| (*s).to_string())
                .collect()),
        }
    }

    /// Varsayılan hızlı cevap listesini günceller.
    pub async fn set_quick_replies(&self, replies: &[String]) -> Result<Vec<String>, DbError> {
        let value_json = serde_json::to_string(replies)?;
        sqlx::query(
            r#"
            INSERT INTO settings (key, value_json)
            VALUES (?1, ?2)
            ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json
            "#,
        )
        .bind(SETTINGS_KEY_QUICK_REPLIES)
        .bind(&value_json)
        .execute(&self.pool)
        .await?;

        Ok(replies.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn setup_db() -> Db {
        Db::connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite db bağlanmalı")
    }

    #[tokio::test]
    async fn test_register_preserves_admin_renamed_board_name() {
        let db = setup_db().await;

        let initial = db
            .upsert_board_on_register(
                "board-1",
                "etap-10a",
                "etap-10a.local",
                "192.168.1.10",
                Some("ogretmen1"),
                false,
                "0.1.0",
            )
            .await
            .expect("ilk kayıt başarılı olmalı");
        assert_eq!(initial.name, "etap-10a");
        assert_eq!(initial.agent_version, "0.1.0");
        assert!(initial.online);

        let renamed = db
            .rename_board("board-1", "10-A Sınıfı")
            .await
            .expect("rename başarılı olmalı")
            .expect("tahta bulunmalı");
        assert_eq!(renamed.name, "10-A Sınıfı");

        let reregistered = db
            .upsert_board_on_register(
                "board-1",
                "etap-10a-yeni",
                "etap-10a-v2.local",
                "192.168.1.99",
                Some("ogretmen2"),
                true,
                "0.1.2",
            )
            .await
            .expect("tekrar kayıt başarılı olmalı");

        assert_eq!(reregistered.name, "10-A Sınıfı");
        assert_eq!(reregistered.hostname, "etap-10a-v2.local");
        assert_eq!(reregistered.ip, "192.168.1.99");
        assert_eq!(reregistered.active_user.as_deref(), Some("ogretmen2"));
        assert_eq!(reregistered.agent_version, "0.1.2");
        assert!(reregistered.is_locked);
        assert!(reregistered.online);
    }

    #[tokio::test]
    async fn test_list_boards_orders_online_first() {
        let db = setup_db().await;

        db.upsert_board_on_register("b1", "12-A", "h1", "10.0.0.1", None, false, "0.1.0")
            .await
            .unwrap();
        db.upsert_board_on_register("b2", "9-A", "h2", "10.0.0.2", None, false, "0.1.0")
            .await
            .unwrap();
        db.upsert_board_on_register("b3", "10-B", "h3", "10.0.0.3", None, false, "0.1.0")
            .await
            .unwrap();
        db.upsert_board_on_register("b4", "11-C", "h4", "10.0.0.4", None, false, "0.1.0")
            .await
            .unwrap();

        db.set_board_offline("b2").await.unwrap();
        db.set_board_offline("b4").await.unwrap();

        let boards = db.list_boards().await.unwrap();
        let summary: Vec<(&str, bool)> = boards
            .iter()
            .map(|b| (b.name.as_str(), b.online))
            .collect();

        assert_eq!(
            summary,
            vec![
                ("10-B", true),
                ("12-A", true),
                ("11-C", false),
                ("9-A", false),
            ]
        );
    }

    #[tokio::test]
    async fn test_delete_board_preserves_delivery_history() {
        let db = setup_db().await;

        db.upsert_board_on_register(
            "b-del",
            "Fen Laboratuvarı",
            "fen-lab",
            "10.0.0.20",
            Some("ayse"),
            false,
            "0.1.0",
        )
        .await
        .unwrap();

        let (ann, deliveries) = db
            .create_announcement(
                "Toplantı saat 15:00'te.",
                ReplyType::FreeText,
                true,
                &["Tamam".to_string()],
                "admin",
                &[("b-del".to_string(), true)],
            )
            .await
            .unwrap();
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].board_name_snapshot, "Fen Laboratuvarı");

        db.update_delivery_result(
            &ann.id,
            "b-del",
            DeliveryStatus::Replied,
            Some("Geliyorum"),
            Some("Ayşe Yılmaz"),
            "2026-12-29T12:05:00Z",
        )
        .await
        .unwrap()
        .expect("teslimat güncellenmeli");

        let deleted = db.delete_board("b-del").await.unwrap();
        assert!(deleted);
        assert!(db.get_board("b-del").await.unwrap().is_none());

        let (fetched_ann, fetched_deliveries) = db
            .get_announcement_with_deliveries(&ann.id)
            .await
            .unwrap()
            .expect("duyuru korunmalı");

        assert_eq!(fetched_ann.id, ann.id);
        assert_eq!(fetched_deliveries.len(), 1);
        assert_eq!(fetched_deliveries[0].board_id, "b-del");
        assert_eq!(fetched_deliveries[0].board_name_snapshot, "Fen Laboratuvarı");
        assert_eq!(fetched_deliveries[0].status, DeliveryStatus::Replied);
        assert_eq!(fetched_deliveries[0].reply_text.as_deref(), Some("Geliyorum"));
        assert_eq!(
            fetched_deliveries[0].teacher_name.as_deref(),
            Some("Ayşe Yılmaz")
        );
    }

    #[tokio::test]
    async fn test_create_announcement_and_retry_unreachable() {
        let db = setup_db().await;

        db.upsert_board_on_register("b-on", "10-A", "h-on", "10.0.0.1", None, false, "0.1.0")
            .await
            .unwrap();
        db.upsert_board_on_register("b-off", "10-B", "h-off", "10.0.0.2", None, false, "0.1.0")
            .await
            .unwrap();
        db.set_board_offline("b-off").await.unwrap();

        let (ann, deliveries) = db
            .create_announcement(
                "Acil duyuru",
                ReplyType::AckOnly,
                false,
                &[],
                "mudur",
                &[("b-on".to_string(), true), ("b-off".to_string(), false)],
            )
            .await
            .unwrap();

        assert_eq!(deliveries.len(), 2);
        let d_on = deliveries.iter().find(|d| d.board_id == "b-on").unwrap();
        let d_off = deliveries.iter().find(|d| d.board_id == "b-off").unwrap();
        assert_eq!(d_on.status, DeliveryStatus::Pending);
        assert_eq!(d_off.status, DeliveryStatus::Unreachable);

        // b-on okundu olarak işaretlensin; retry çağrıldığında etkilenmemeli
        db.update_delivery_result(
            &ann.id,
            "b-on",
            DeliveryStatus::Read,
            None,
            Some("Mehmet"),
            "2026-12-29T12:01:00Z",
        )
        .await
        .unwrap();

        let retried = db
            .mark_unreachable_for_retry(&ann.id, &["b-on".to_string(), "b-off".to_string()])
            .await
            .unwrap();

        assert_eq!(retried.len(), 1);
        assert_eq!(retried[0].board_id, "b-off");
        assert_eq!(retried[0].status, DeliveryStatus::Pending);

        let (_, all_deliveries) = db
            .get_announcement_with_deliveries(&ann.id)
            .await
            .unwrap()
            .unwrap();
        let final_on = all_deliveries.iter().find(|d| d.board_id == "b-on").unwrap();
        let final_off = all_deliveries
            .iter()
            .find(|d| d.board_id == "b-off")
            .unwrap();
        assert_eq!(final_on.status, DeliveryStatus::Read);
        assert_eq!(final_off.status, DeliveryStatus::Pending);
    }

    #[tokio::test]
    async fn test_recent_unique_messages_returns_latest_10_unique() {
        let db = setup_db().await;

        for i in 1..=12 {
            let msg = format!("Mesaj {i}");
            db.create_announcement(&msg, ReplyType::AckOnly, false, &[], "admin", &[])
                .await
                .unwrap();
        }
        // Eski bir mesajı tekrar gönder: en üste çıkmalı ve tekilleştirilmeli
        db.create_announcement("Mesaj 2", ReplyType::AckOnly, false, &[], "admin", &[])
            .await
            .unwrap();

        let recent = db.list_recent_unique_messages(10).await.unwrap();
        assert_eq!(recent.len(), 10);
        assert_eq!(
            recent,
            vec![
                "Mesaj 2",
                "Mesaj 12",
                "Mesaj 11",
                "Mesaj 10",
                "Mesaj 9",
                "Mesaj 8",
                "Mesaj 7",
                "Mesaj 6",
                "Mesaj 5",
                "Mesaj 4",
            ]
        );

        let listed = db.list_announcements(3).await.unwrap();
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].body, "Mesaj 2");
        assert_eq!(listed[1].body, "Mesaj 12");
        assert_eq!(listed[2].body, "Mesaj 11");
    }

    #[tokio::test]
    async fn test_quick_replies_default_and_update() {
        let db = setup_db().await;

        let defaults = db.get_quick_replies().await.unwrap();
        let expected_defaults: Vec<String> = DEFAULT_QUICK_REPLIES
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(defaults, expected_defaults);

        let updated_input = vec!["Anlaşıldı".to_string(), "5 dk içinde".to_string()];
        let saved = db.set_quick_replies(&updated_input).await.unwrap();
        assert_eq!(saved, updated_input);

        let fetched = db.get_quick_replies().await.unwrap();
        assert_eq!(fetched, updated_input);
    }

    #[tokio::test]
    async fn test_heartbeat_and_offline_helpers() {
        let db = setup_db().await;

        db.upsert_board_on_register("b1", "9-A", "h1", "10.0.0.1", None, false, "0.1.0")
            .await
            .unwrap();
        let updated = db
            .update_board_heartbeat("b1", Some("ali"), true)
            .await
            .unwrap()
            .expect("tahta bulunmalı");
        assert_eq!(updated.active_user.as_deref(), Some("ali"));
        assert!(updated.is_locked);
        assert!(updated.online);

        assert!(db
            .update_board_heartbeat("yok", None, false)
            .await
            .unwrap()
            .is_none());

        db.set_all_boards_offline().await.unwrap();
        let b1 = db.get_board("b1").await.unwrap().unwrap();
        assert!(!b1.online);
    }

    #[tokio::test]
    async fn test_update_delivery_result_clamps_reply_text() {
        let db = setup_db().await;
        db.upsert_board_on_register("b1", "10-A", "h1", "10.0.0.1", None, false, "0.1.0")
            .await
            .unwrap();
        let (ann, _) = db
            .create_announcement(
                "Test duyuru",
                ReplyType::FreeText,
                false,
                &[],
                "admin",
                &[("b1".to_string(), true)],
            )
            .await
            .unwrap();

        let oversized = "ğ".repeat(protocol::MAX_ANNOUNCEMENT_CHARS + 500);
        let updated = db
            .update_delivery_result(
                &ann.id,
                "b1",
                DeliveryStatus::Replied,
                Some(&oversized),
                Some("Öğretmen"),
                "2026-12-29T12:00:00Z",
            )
            .await
            .unwrap()
            .expect("teslimat güncellenmeli");

        let saved = updated.reply_text.expect("reply_text olmalı");
        assert_eq!(saved.chars().count(), protocol::MAX_ANNOUNCEMENT_CHARS);
    }

    #[tokio::test]
    async fn test_file_sqlite_enables_wal_mode() {
        let db_path = std::env::temp_dir().join(format!(
            "etap-mys-wal-test-{}-{}.db",
            std::process::id(),
            Uuid::new_v4()
        ));
        let url = format!("sqlite://{}", db_path.display());
        let db = Db::connect(&url).await.expect("dosya sqlite bağlanmalı");

        let mode: String = sqlx::query_scalar("PRAGMA journal_mode;")
            .fetch_one(&db.pool)
            .await
            .expect("journal_mode okunmalı");
        assert_eq!(mode.to_ascii_lowercase(), "wal");

        drop(db);
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
    }
}
