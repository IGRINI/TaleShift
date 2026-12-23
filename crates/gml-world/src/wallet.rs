use crate::PlayerCharacter;
use gml_types::ContentLocale;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const SILVER: u64 = 20;
const GOLD: u64 = 50 * SILVER;
const PLATINUM: u64 = 100 * GOLD;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "serde_json::Map<String, Value>", into = "Coins")]
pub struct Wallet(u64);

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Coins {
    bronze: u64,
    silver: u64,
    gold: u64,
    platinum: u64,
}

impl TryFrom<serde_json::Map<String, Value>> for Wallet {
    type Error = String;

    fn try_from(fields: serde_json::Map<String, Value>) -> Result<Self, Self::Error> {
        let coins: Coins =
            serde_json::from_value(Value::Object(fields)).map_err(|e| e.to_string())?;
        let total = [
            (coins.silver, SILVER),
            (coins.gold, GOLD),
            (coins.platinum, PLATINUM),
        ]
        .into_iter()
        .try_fold(coins.bronze, |sum, (count, value)| {
            sum.checked_add(count.checked_mul(value)?)
        });
        total
            .map(Self)
            .ok_or_else(|| "Wallet amount is too large".into())
    }
}

impl From<Wallet> for Coins {
    fn from(wallet: Wallet) -> Self {
        Self {
            bronze: wallet.0 % SILVER,
            silver: wallet.0 % GOLD / SILVER,
            gold: wallet.0 % PLATINUM / GOLD,
            platinum: wallet.0 / PLATINUM,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Change {
    Receive(Wallet),
    Spend(Wallet),
}

impl Wallet {
    pub fn is_empty(&self) -> bool {
        self.0 == 0
    }

    pub fn tier_names(locale: ContentLocale) -> [&'static str; 4] {
        match locale {
            ContentLocale::Russian => [
                "Платиновая монета",
                "Золотая монета",
                "Серебряная монета",
                "Бронзовая монета",
            ],
            ContentLocale::English => ["Platinum coin", "Gold coin", "Silver coin", "Bronze coin"],
        }
    }

    pub fn label(self, locale: ContentLocale) -> String {
        let coins = Coins::from(self);
        [coins.platinum, coins.gold, coins.silver, coins.bronze]
            .into_iter()
            .zip(Self::tier_names(locale))
            .filter(|(count, _)| *count > 0)
            .map(|(count, name)| match locale {
                ContentLocale::English if count != 1 => format!("{count} {name}s"),
                ContentLocale::Russian => {
                    let stem = name.trim_end_matches("ая монета").to_lowercase();
                    let ending = match (count % 100, count % 10) {
                        (11..=14, _) => "ых монет",
                        (_, 1) => "ая монета",
                        (_, 2..=4) => "ые монеты",
                        _ => "ых монет",
                    };
                    format!("{count} {stem}{ending}")
                }
                _ => format!("{count} {name}"),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub(crate) fn percentage_rounded_up(self, percent: u64) -> Result<Self, String> {
        let amount = (u128::from(self.0) * u128::from(percent)).div_ceil(100);
        u64::try_from(amount)
            .map(Self)
            .map_err(|_| "Wallet overflow".into())
    }

    pub(crate) fn receive(self, amount: Self) -> Result<Self, String> {
        self.0
            .checked_add(amount.0)
            .map(Self)
            .ok_or_else(|| "Wallet overflow".into())
    }

    pub(crate) fn spend(self, amount: Self) -> Result<Self, String> {
        self.0.checked_sub(amount.0).map(Self).ok_or_else(|| {
            format!("Insufficient funds. Current wallet: {}", serde_json::json!(self))
        })
    }

    pub(crate) fn validated_patch(self, fields: &Value) -> Result<Self, String> {
        for key in [
            "inventory",
            "inventory_add",
            "inventory_remove",
            "equipment",
            "equipment_add",
            "equipment_remove",
        ] {
            if let Some(entries) = fields.get(key) {
                for entry in crate::helpers::as_list(entries) {
                    let text = crate::helpers::as_str(&entry);
                    if Self::parse(&text).is_some() {
                        return Err("Coins belong in wallet_change. Retry the whole patch with spend or receive.".into());
                    }
                }
            }
        }
        let Some(value) = fields.get("wallet_change") else {
            return Ok(self);
        };
        let change: Change = serde_json::from_value(value.clone())
            .map_err(|e| format!("Invalid wallet_change: {e}"))?;
        match change {
            Change::Spend(Wallet(0)) | Change::Receive(Wallet(0)) => {
                Err("Empty wallet_change".into())
            }
            Change::Receive(amount) => self.receive(amount),
            Change::Spend(amount) => self.spend(amount),
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let mut text = text
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if let Some((head, tail)) = text.split_once(" — ").or_else(|| text.split_once(": ")) {
            text = match head {
                "кошелёк" | "кошелек" | "кошель" | "деньги" | "монеты" | "wallet" | "purse"
                | "money" | "coins" => tail.to_owned(),
                _ if denomination(head).is_some() => format!("{tail} {head}"),
                _ => head.to_owned(),
            };
        }
        text.replace(" и ", ",")
            .replace(" and ", ",")
            .replace([';', '·'], ",")
            .split(',')
            .try_fold(Self::default(), |balance, part| {
                let part = part.trim();
                let end = part.find(|c: char| !c.is_ascii_digit() && c != ' ')?;
                let digits = part[..end].trim();
                if digits.split(' ').skip(1).any(|group| group.len() != 3) {
                    return None;
                }
                let count = digits.replace(' ', "").parse::<u64>().ok()?;
                let unit = denomination(part[end..].trim())?;
                balance.receive(Self(count.checked_mul(unit)?)).ok()
            })
    }
}

fn denomination(name: &str) -> Option<u64> {
    Some(match name {
        "бронза"
        | "бронзы"
        | "бронзу"
        | "медь"
        | "меди"
        | "мм"
        | "грош"
        | "гроша"
        | "грошей"
        | "медяк"
        | "медяка"
        | "медяков"
        | "медный грош"
        | "медных гроша"
        | "медных грошей"
        | "медные гроши"
        | "медная монета"
        | "медные монеты"
        | "медных монеты"
        | "медных монет"
        | "бронзовая монета"
        | "бронзовые монеты"
        | "бронзовых монеты"
        | "бронзовых монет"
        | "медный"
        | "медных"
        | "бронзовых"
        | "bronze"
        | "bronze coin"
        | "bronze coins"
        | "bronze piece"
        | "bronze pieces"
        | "copper"
        | "copper coin"
        | "copper coins"
        | "copper piece"
        | "copper pieces"
        | "cp"
        | "bp" => 1,
        "серебро"
        | "серебра"
        | "см"
        | "серебряник"
        | "серебряника"
        | "серебряников"
        | "серебряный луч"
        | "серебряных луча"
        | "серебряных лучей"
        | "серебряный"
        | "серебряных"
        | "серебряная монета"
        | "серебряные монеты"
        | "серебряных монеты"
        | "серебряных монет"
        | "silver"
        | "silver coin"
        | "silver coins"
        | "silver piece"
        | "silver pieces"
        | "sp" => SILVER,
        "золото"
        | "золота"
        | "зм"
        | "золотой"
        | "золотых"
        | "золотой соляр"
        | "золотых соляра"
        | "золотых соляров"
        | "золотая монета"
        | "золотые монеты"
        | "золотых монеты"
        | "золотых монет"
        | "gold"
        | "gold coin"
        | "gold coins"
        | "gold piece"
        | "gold pieces"
        | "gp" => GOLD,
        "платина"
        | "платины"
        | "платину"
        | "пм"
        | "платиновый"
        | "платиновых"
        | "платиновая монета"
        | "платиновые монеты"
        | "платиновых монет"
        | "платиновых монеты"
        | "platinum"
        | "platinum coin"
        | "platinum coins"
        | "platinum piece"
        | "platinum pieces"
        | "pp" => PLATINUM,
        _ => return None,
    })
}

impl PlayerCharacter {
    pub fn restore_wallet(&mut self, saved: Option<&Value>) {
        if let Some(wallet) = saved.and_then(|raw| serde_json::from_value(raw.clone()).ok()) {
            self.wallet = wallet;
            return;
        }
        self.inventory.retain(|entry| {
            let Some(amount) = Wallet::parse(entry) else {
                return true;
            };
            let Ok(balance) = self.wallet.receive(amount) else {
                return true;
            };
            self.wallet = balance;
            false
        });
    }
}
