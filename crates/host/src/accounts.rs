use axum::{Json, extract::State, http::StatusCode};
use griddle_api as api;
use griddle_schwab::AccountNumber;
use rusqlite::{Connection, OptionalExtension};

use crate::{Body, Failure, Host, Result, session::Session, valid_account};

pub(crate) fn saved(db: &Connection) -> Result<(Option<String>, i64)> {
    Ok(db
        .query_row(
            "SELECT account,revision FROM schwab_default WHERE id=1",
            [],
            |row| Ok((Some(row.get(0)?), row.get(1)?)),
        )
        .optional()?
        .unwrap_or_default())
}

fn resolve<'a>(accounts: &'a [AccountNumber], chosen: Option<&str>) -> Option<&'a AccountNumber> {
    match chosen {
        Some(id) => accounts.iter().find(|account| account.hash_value == id),
        None if accounts.len() == 1 => accounts.first(),
        None => None,
    }
    .filter(|account| valid_account(&account.hash_value))
}

impl Host {
    /// Returns the linked account the default resolved to, and the settings revision
    /// that an unbound Live preview must still match when claimed for submission.
    pub(crate) async fn resolve_default(&self, session: &Session) -> Result<(AccountNumber, i64)> {
        let (saved, revision) = self.0.db.read(saved)?;
        let chosen = self.0.account.as_deref().or(saved.as_deref());
        let account = resolve(&session.accounts(false).await?, chosen)
            .cloned()
            .ok_or(Failure(
                StatusCode::SERVICE_UNAVAILABLE,
                api::ErrorCode::BrokerUnavailable,
                "Select an available Schwab account in Settings",
            ))?;
        Ok((account, revision))
    }

    pub(crate) async fn default_account(&self, session: &Session) -> Result<String> {
        Ok(self.resolve_default(session).await?.0.hash_value)
    }
}

/// A position's account must still be linked under the current Schwab sign-in.
pub(crate) async fn linked(session: &Session, chosen: &str) -> Result<AccountNumber> {
    resolve(&session.accounts(false).await?, Some(chosen))
        .cloned()
        .ok_or(Failure(
            StatusCode::SERVICE_UNAVAILABLE,
            api::ErrorCode::BrokerUnavailable,
            "This position's Schwab account is not linked to the current sign-in",
        ))
}

pub(crate) fn last_four(account: &AccountNumber) -> String {
    let number = &account.account_number;
    if number.len() > 4 && number.bytes().all(|byte| byte.is_ascii_digit()) {
        number[number.len() - 4..].to_owned()
    } else {
        String::new()
    }
}

fn view(accounts: &[AccountNumber], chosen: Option<&str>, locked: bool) -> api::SchwabAccounts {
    api::SchwabAccounts {
        accounts: accounts
            .iter()
            .filter(|account| valid_account(&account.hash_value))
            .map(|account| api::SchwabAccount {
                id: account.hash_value.clone(),
                last_four: last_four(account),
            })
            .collect(),
        default_id: resolve(accounts, chosen).map(|account| account.hash_value.clone()),
        locked,
    }
}

pub(crate) async fn list(State(host): State<Host>) -> Result<Json<api::SchwabAccounts>> {
    let session = host.session();
    let accounts = session.accounts(false).await?;
    if host.session().id != session.id {
        return Err(Failure::conflict(
            "The Schwab connection changed. Reload the accounts.",
        ));
    }
    let (saved, _) = host.0.db.read(saved)?;
    let pinned = host.0.account.as_deref();
    Ok(Json(view(
        &accounts,
        pinned.or(saved.as_deref()),
        pinned.is_some(),
    )))
}

/// Saves only an account linked by the current token. No order or position is
/// moved when the selection changes, and retries of the same choice are harmless.
pub(crate) async fn select(
    State(host): State<Host>,
    Body(input): Body<api::SelectSchwabAccount>,
) -> Result<Json<api::SchwabAccounts>> {
    if host.0.account.is_some() {
        return Err(Failure::conflict(
            "The default account is set by the host's --account option",
        ));
    }
    if !valid_account(&input.account_id) {
        return Err(Failure::invalid("Select a linked Schwab account"));
    }
    let session = host.session();
    let accounts = session.accounts(true).await?;
    if resolve(&accounts, Some(&input.account_id)).is_none() {
        return Err(Failure::invalid("Select a linked Schwab account"));
    }
    let _sign_ins = host.sign_ins();
    if host.session().id != session.id {
        return Err(Failure::conflict(
            "The Schwab connection changed. Reload the accounts.",
        ));
    }
    host.0.db.write(|tx| {
        tx.execute(
            "INSERT INTO schwab_default(id,account,revision) VALUES(1,?1,1)
             ON CONFLICT(id) DO UPDATE SET account=excluded.account, revision=revision+1
             WHERE account<>excluded.account",
            [&input.account_id],
        )?;
        Ok(())
    })?;
    Ok(Json(view(&accounts, Some(&input.account_id), false)))
}
