//! Configurações persistidas da instância (ticket #219).
//!
//! Base SQLite chave-valor ao lado do Maildir (`.lauda_settings.db`,
//! sobrescrevível por `LAUDA_SETTINGS_DB_PATH`). Hoje guarda a
//! configuração de autenticação; a configuração gravada aqui prevalece
//! sobre o ambiente da subida, e o ambiente é o padrão quando nada foi
//! gravado.

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, params};

use crate::config::{AuthConfig, AuthMethod};

const KEY_AUTH_METHOD: &str = "auth.method";
const KEY_AUTH_IMAP_URL: &str = "auth.imap_url";
const KEY_AUTH_SMTP_URL: &str = "auth.smtp_url";
const KEY_AUTH_LDAP_URL: &str = "auth.ldap_url";
const KEY_AUTH_LDAP_TEMPLATE: &str = "auth.ldap_bind_template";

#[derive(Clone)]
pub struct SettingsStore {
    conn: Arc<Mutex<Connection>>,
}

impl SettingsStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        let conn = Connection::open(path)
            .map_err(|e| format!("abrir a base de configurações {}: {e}", path.display()))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )
        .map_err(|e| format!("preparar a base de configurações: {e}"))?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn open_in_memory() -> Result<Self, String> {
        let conn = Connection::open_in_memory()
            .map_err(|e| format!("abrir a base de configurações em memória: {e}"))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )
        .map_err(|e| format!("preparar a base de configurações: {e}"))?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn get(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT value FROM settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| format!("ler a configuração '{key}': {e}"))
    }

    pub fn set(&self, key: &str, value: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|e| format!("gravar a configuração '{key}': {e}"))?;
        Ok(())
    }

    pub fn delete(&self, key: &str) -> Result<(), String> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM settings WHERE key = ?1", params![key])
            .map_err(|e| format!("apagar a configuração '{key}': {e}"))?;
        Ok(())
    }

    /// Grava a configuração de autenticação. Campo ausente apaga a
    /// chave: a base nunca guarda URL vazia fingindo configuração.
    pub fn save_auth_config(&self, config: &AuthConfig) -> Result<(), String> {
        self.set(KEY_AUTH_METHOD, config.method.as_str())?;
        let pairs = [
            (KEY_AUTH_IMAP_URL, &config.imap_url),
            (KEY_AUTH_SMTP_URL, &config.smtp_url),
            (KEY_AUTH_LDAP_URL, &config.ldap_url),
            (KEY_AUTH_LDAP_TEMPLATE, &config.ldap_bind_template),
        ];
        for (key, value) in pairs {
            match value {
                Some(v) => self.set(key, v)?,
                None => self.delete(key)?,
            }
        }
        Ok(())
    }

    /// Lê a configuração de autenticação gravada, campo a campo sobre o
    /// `fallback` (ambiente). Sem método gravado, devolve o fallback
    /// inteiro: nada salvo = instância nunca reconfigurada.
    pub fn load_auth_config(&self, fallback: &AuthConfig) -> AuthConfig {
        let Ok(Some(method_raw)) = self.get(KEY_AUTH_METHOD) else {
            return fallback.clone();
        };
        let Ok(method) = AuthMethod::parse(&method_raw) else {
            return fallback.clone();
        };
        let mut config = fallback.clone();
        config.method = method;
        let fields = [
            (KEY_AUTH_IMAP_URL, &mut config.imap_url),
            (KEY_AUTH_SMTP_URL, &mut config.smtp_url),
            (KEY_AUTH_LDAP_URL, &mut config.ldap_url),
            (KEY_AUTH_LDAP_TEMPLATE, &mut config.ldap_bind_template),
        ];
        for (key, slot) in fields {
            if let Ok(saved) = self.get(key) {
                *slot = saved;
            }
        }
        config
    }
}
