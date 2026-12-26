use axum::{Json, extract::State, http::StatusCode};
use griddle_api as api;
use griddle_schwab::AccountNumber;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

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
    accounts.iter().find(|account| {
        valid_account(&account.hash_value) && chosen.is_none_or(|id| account.hash_value == id)
    })
}

/// Captures the policy used for a new Live trade so a change cannot silently
/// switch the account between selection and commit.
#[derive(Serialize, Deserialize)]
pub(crate) struct Routing {
    strategy_account: Option<String>,
    default_revision: Option<i64>,
}

impl Routing {
    pub(crate) fn verify(&self, db: &Connection, strategy: Option<&str>) -> Result<()> {
        if crate::trades::strategy_account(db, strategy)? != self.strategy_account {
            return Err(Failure::stale(
                "The strategy's Schwab account changed. Try again.",
            ));
        }
        if let Some(revision) = self.default_revision
            && saved(db)?.1 != revision
        {
            return Err(Failure::stale(
                "The default Schwab account changed. Try again.",
            ));
        }
        Ok(())
    }
}

impl Host {
    /// Returns the linked account the default resolved to, and the settings revision
    /// that an unbound Live preview must still match when claimed for submission.
    async fn resolve_default(&self, session: &Session) -> Result<(AccountNumber, i64)> {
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

    /// A mapped strategy overrides the default for a new Live order or position.
    /// An unavailable mapping fails closed until the user changes it.
    pub(crate) async fn new_trade_account(
        &self,
        session: &Session,
        strategy: Option<&str>,
    ) -> Result<(AccountNumber, Routing)> {
        let strategy_account = self
            .0
            .db
            .read(|db| crate::trades::strategy_account(db, strategy))?;
        if let Some(id) = &strategy_account {
            let account = resolve(&session.accounts(false).await?, Some(id))
                .cloned()
                .ok_or(Failure(
                    StatusCode::SERVICE_UNAVAILABLE,
                    api::ErrorCode::BrokerUnavailable,
                    "The strategy's Schwab account is unavailable. Update the strategy in Settings.",
                ))?;
            Ok((
                account,
                Routing {
                    strategy_account,
                    default_revision: None,
                },
            ))
        } else {
            let (account, revision) = self.resolve_default(session).await?;
            Ok((
                account,
                Routing {
                    strategy_account,
                    default_revision: Some(revision),
                },
            ))
        }
    }
}

/// Checks an account against a fresh brokerage response before saving a choice.
pub(crate) async fn linked_for_setting(session: &Session, id: &str) -> Result<Vec<AccountNumber>> {
    if !valid_account(id) {
        return Err(Failure::invalid("Select a linked Schwab account"));
    }
    let accounts = session.accounts(true).await?;
    if resolve(&accounts, Some(id)).is_none() {
        return Err(Failure::invalid("Select a linked Schwab account"));
    }
    Ok(accounts)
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
        automatic: chosen.is_none(),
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
    let session = host.session();
    let accounts = linked_for_setting(&session, &input.account_id).await?;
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
