use super::*;
use crate::{
    helpers::{item_entry_string, item_tail},
    wallet::Wallet,
};
use gml_types::ContentLocale;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Request {
    op: String,
    request_id: String,
    name: String,
    details: String,
    id: String,
    filter: String,
    spec: Option<Spec>,
    quantity: Option<u64>,
    enchantment: String,
    preview: bool,
}

pub(super) fn index(list: &[String], name: &str) -> Result<usize, String> {
    let mut found = list
        .iter()
        .enumerate()
        .filter(|(_, v)| item_head(v) == name);
    let at = found.next().ok_or("Unknown item name")?.0;
    if found.next().is_some() {
        return Err("Ambiguous item name".into());
    }
    Ok(at)
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name == name.trim()
        && item_head(name) == name
        && name.chars().count() <= 160
        && !name.chars().any(char::is_control)
        && Wallet::parse(name).is_none()
}

pub(super) fn split_value(value: u64, quantity: u64, total: u64) -> u64 {
    (u128::from(value) * u128::from(quantity) / u128::from(total)) as u64
}

impl World {
    fn next_good_id(&mut self) -> Result<String, String> {
        loop {
            self.economy.serial = self
                .economy
                .serial
                .checked_add(1)
                .ok_or("Item ID overflow")?;
            let id = format!("good_{}", self.economy.serial);
            if !self.economy.items.contains_key(&id)
                && !self.scene.items.iter().any(|i| i.item_id == id)
            {
                return Ok(id);
            }
        }
    }

    pub(super) fn check_name(&self, name: &str) -> Result<(), String> {
        if !valid_name(name) {
            return Err("Provide a distinct non-currency name without an em dash separator".into());
        }
        if self
            .player_character
            .inventory
            .iter()
            .chain(&self.player_character.equipment)
            .any(|v| item_head(v).to_lowercase() == name.to_lowercase())
            || self
                .economy
                .items
                .values()
                .any(|g| g.name.to_lowercase() == name.to_lowercase())
        {
            return Err("Name in use. Give the new lot a distinct name.".into());
        }
        Ok(())
    }

    pub fn register_good(&mut self, name: &str, spec: Spec) -> Result<Value, String> {
        if !valid_name(name) || self.economy.owned_id(name).is_some() {
            return Err("Invalid or already registered item".into());
        }
        if self
            .player_character
            .inventory
            .iter()
            .chain(&self.player_character.equipment)
            .filter(|v| item_head(v).to_lowercase() == name.to_lowercase())
            .count()
            != 1
        {
            return Err("Need one exact existing item".into());
        }
        let pc = &self.player_character;
        let location = if pc.equipment.iter().any(|v| item_head(v) == name) {
            index(&pc.equipment, name)?;
            if pc.inventory.iter().any(|v| item_head(v) == name) {
                return Err("Ambiguous item".into());
            }
            Location::Equipment
        } else {
            index(&pc.inventory, name)?;
            Location::Inventory
        };
        let good = Good {
            name: name.to_string(),
            spec,
            quality: LootQuality::Common,
            source: None,
            location,
            basis: None,
        };
        if location == Location::Equipment {
            self.check_slot(&good)?;
        }
        good.estimate()?;
        let id = self.next_good_id()?;
        self.economy.items.insert(id.clone(), good);
        self.normalize_ammunition_name(&id);
        self.economy.items[&id].view(&id)
    }

    fn check_slot(&self, good: &Good) -> Result<(), String> {
        let slot = find_recipe(&good.spec.kind)?.slot;
        if slot.is_empty() {
            return Err("Not equippable".into());
        }
        if self.economy.held().any(|(_, other)| {
            other.location == Location::Equipment
                && find_recipe(&other.spec.kind).is_ok_and(|r| r.slot == slot)
        }) {
            return Err(format!("Unequip the item in slot {slot} first"));
        }
        Ok(())
    }

    fn payment(&mut self, amount: u64, income: bool) -> Result<(), String> {
        if amount == 0 {
            return Ok(());
        }
        let key = if income { "receive" } else { "spend" };
        let wallet = &mut self.player_character.wallet;
        *wallet = wallet.validated_patch(&json!({"wallet_change":{(key):{"bronze":amount}}}))?;
        Ok(())
    }

    fn spend_good(&mut self, id: &str, g: &Good, amount: u64) -> Result<(), String> {
        if g.location != Location::Inventory || amount == 0 || amount > g.spec.quantity {
            return Err("Not enough in inventory. Unequip before using.".into());
        }
        let idx = index(&self.player_character.inventory, &g.name)?;
        if amount == g.spec.quantity {
            self.economy.items.remove(id);
            self.player_character.inventory.remove(idx);
        } else {
            let mut left = g.clone();
            left.spec.quantity -= amount;
            if let Some(b) = left.basis {
                left.basis = Some(b - split_value(b, amount, g.spec.quantity));
            }
            let ru = self.world_canon.content_locale == ContentLocale::Russian;
            let name = match (g.spec.kind.as_str(), ru) {
                ("paper_scrap", true) => "Бумажные обрезки",
                ("paper_scrap", false) => "Paper scraps",
                _ => g.name.split(" × ").next().unwrap_or(&g.name),
            };
            let label = format!("{name} × {}", left.spec.quantity);
            let mut unique = label.clone();
            for n in 2.. {
                if self.check_name(&unique).is_ok() {
                    break;
                }
                if n > 1000 {
                    return Err("Cannot name remaining lot".into());
                }
                unique = format!("{label} ({n})");
            }
            left.name = unique;
            let details = item_tail(&self.player_character.inventory[idx]);
            self.player_character.inventory[idx] = item_entry_string(&left.name, details);
            self.economy.items.insert(id.to_string(), left);
        }
        Ok(())
    }

    pub fn economy_action(&mut self, args: &Value) -> Result<Value, String> {
        let req: Request = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
        match req.op.as_str() {
            "catalog" => return Ok(catalog(&req.filter)),
            "inventory" => return Ok(self.goods_view()),
            "quote" if req.id.is_empty() => {
                let spec = req.spec.ok_or("Provide spec or existing id")?;
                let estimate = spec.quote(LootQuality::Common, None, None)?;
                return Ok(json!({"spec":spec,"estimate":estimate}));
            }
            "quote" => return self.owned(&req.id)?.view(&req.id),
            _ => {}
        }
        if req.preview {
            let ledger = self.economy.clone();
            let original = self.player_character.clone();
            self.player_character.wallet =
                serde_json::from_value(json!({"bronze":u64::MAX/2})).unwrap();
            let preview = self.trade(&req);
            self.economy = ledger;
            self.player_character = original;
            let mut preview = preview?;
            preview["preview"] = json!(true);
            preview["wallet"] = json!(self.player_character.wallet);
            return Ok(preview);
        }
        if req.request_id.trim().is_empty() || req.request_id.len() > 128 {
            return Err("A unique request_id is required for transactions".into());
        }
        let key = crate::state_record::canonical_json(args);
        if key.len() > 8192 {
            return Err("Transaction too large".into());
        }
        if let Some((_, prev, result)) = self
            .economy
            .receipts
            .iter()
            .find(|(id, _, _)| id == &req.request_id)
        {
            if prev != &key {
                return Err("request_id reused with different transaction".into());
            }
            let mut response = result.clone();
            response["replayed"] = json!(true);
            response["wallet"] = json!(self.player_character.wallet);
            return Ok(response);
        }
        let balance = self.player_character.wallet;
        let before = self.economy.clone();
        let pc = self.player_character.clone();
        let mut result = match self.trade(&req) {
            Ok(result) => result,
            Err(error) => {
                self.economy = before;
                self.player_character = pc;
                return Err(error);
            }
        };
        self.player_character.card_revision += 1;
        result["wallet_before"] = json!(balance);
        result["wallet"] = json!(self.player_character.wallet);
        result["op"] = json!(req.op);
        self.economy
            .receipts
            .push((req.request_id, key, result.clone()));
        if self.economy.receipts.len() > 64 {
            self.economy.receipts.remove(0);
        }
        Ok(result)
    }

    fn owned(&self, id: &str) -> Result<Good, String> {
        self.economy
            .items
            .get(id)
            .filter(|g| g.location != Location::Scene)
            .cloned()
            .ok_or_else(|| "Unknown owned item. Use economy inventory.".into())
    }

    fn add_good(&mut self, g: Good, details: &str) -> Result<Value, String> {
        if details.chars().count() > 1200 || details.contains('\0') {
            return Err("Invalid item description".into());
        }
        self.check_name(&g.name)?;
        let id = self.next_good_id()?;
        let view = g.view(&id)?;
        self.player_character
            .inventory
            .push(item_entry_string(&g.name, details));
        self.economy.items.insert(id, g);
        Ok(view)
    }

    fn trade(&mut self, req: &Request) -> Result<Value, String> {
        if req.op == "appraise" {
            let spec = req.spec.clone().ok_or("Missing item specification")?;
            return self
                .register_good(&req.name, spec)
                .map(|item| json!({"item":item}));
        }
        if req.op == "buy" {
            let spec = req.spec.clone().ok_or("Missing purchase specification")?;
            let g = Good {
                name: req.name.clone(),
                spec,
                quality: LootQuality::Common,
                source: None,
                location: Location::Inventory,
                basis: None,
            };
            let price = g.estimate()?.buy_bronze;
            self.payment(price, false)?;
            return Ok(json!({"item":self.add_good(g,&req.details)?,"spent_bronze":price}));
        }
        let id = &req.id;
        let mut g = self.owned(id)?;
        let old = g.estimate()?;
        let mut paid = 0;
        match req.op.as_str() {
            "sell" => {
                if old.sell_bronze == 0 {
                    return Err("Lot too small for a bronze coin".into());
                }
                if req.quantity.is_some_and(|n| n != g.spec.quantity) {
                    return Err("Sell the whole lot".into());
                }
                self.spend_good(id, &g, g.spec.quantity)?;
                self.payment(old.sell_bronze, true)?;
                return Ok(json!({"sold":id,"received_bronze":old.sell_bronze}));
            }
            "consume" => {
                let amount = req.quantity.unwrap_or(1);
                if ammunition::is_ammunition(&g.spec.kind) {
                    return self.consume_ammunition(id, amount);
                }
                self.spend_good(id, &g, amount)?;
                return Ok(json!({"consumed":amount,"remaining":g.spec.quantity-amount}));
            }
            "equip" if g.location == Location::Inventory => {
                self.check_slot(&g)?;
                let pc = &mut self.player_character;
                let entry = pc.inventory.remove(index(&pc.inventory, &g.name)?);
                pc.equipment.push(entry);
                g.location = Location::Equipment;
            }
            "unequip" if g.location == Location::Equipment => {
                let pc = &mut self.player_character;
                let entry = pc.equipment.remove(index(&pc.equipment, &g.name)?);
                pc.inventory.push(entry);
                g.location = Location::Inventory;
            }
            "enchant" => {
                if g.spec.wear != Wear::New {
                    return Err("Repair before enchanting".into());
                }
                g.spec.enchantments.push(req.enchantment.clone());
                paid = g.estimate()?.magic_bronze - old.magic_bronze;
            }
            "repair" if g.spec.wear != Wear::New => {
                g.spec.wear = Wear::New;
                paid = g.estimate()?.buy_bronze - old.buy_bronze;
            }
            "craft" | "process" => return self.make_good(req, &g, old),
            _ => return Err("Invalid economy operation or item state".into()),
        }
        self.payment(paid, false)?;
        let item = g.view(id)?;
        self.economy.items.insert(id.clone(), g);
        Ok(json!({"item":item,"spent_bronze":paid}))
    }

    fn make_good(&mut self, req: &Request, g: &Good, old: Estimate) -> Result<Value, String> {
        let mut spec = req.spec.clone().ok_or("Missing output spec")?;
        if g.location != Location::Inventory || g.spec.kind != "raw" || spec.wear != Wear::New {
            return Err("Requires raw materials in inventory and a new output".into());
        }
        let (amount, paid, basis) = if req.op == "process" {
            if g.spec.material != "hide"
                || spec.kind != "raw"
                || !matches!(
                    spec.material.as_str(),
                    "leather" | "rawhide" | "fur" | "parchment"
                )
            {
                return Err("Process a hide into leather, rawhide, fur or parchment".into());
            }
            let size = g
                .source
                .as_ref()
                .map(|s| s.size)
                .unwrap_or(CreatureSize::Medium);
            let usable = match g.spec.wear {
                Wear::New => 100,
                Wear::Worn => 75,
                Wear::Damaged => 40,
            };
            let (yield_pct, fee) = match spec.material.as_str() {
                "rawhide" => (90, 2),
                "leather" => (80, 6),
                "fur" => (75, 7),
                _ => (65, 8),
            };
            let area = hide_area(size);
            spec.quantity = area * usable * yield_pct / 10000;
            let labor = (area * fee).div_ceil(10000);
            (
                1,
                labor,
                split_value(old.buy_bronze, 1, g.spec.quantity) + labor,
            )
        } else {
            if spec.kind == "raw" || spec.material != g.spec.material {
                return Err("Use a recipe for the same material".into());
            }
            let cost = spec.quote(g.quality, None, None)?;
            let units = cost.input_units;
            if units > g.spec.quantity {
                return Err(format!("Recipe needs {units} {}", old.unit));
            }
            let paid = cost.fittings_bronze + cost.labor_bronze + cost.magic_bronze;
            (
                units,
                paid,
                split_value(old.buy_bronze, units, g.spec.quantity),
            )
        };
        let product = Good {
            name: req.name.clone(),
            spec,
            quality: g.quality,
            source: g.source.clone(),
            location: Location::Inventory,
            basis: Some(basis),
        };
        product.estimate()?;
        self.payment(paid, false)?;
        self.spend_good(&req.id, g, amount)?;
        Ok(
            json!({"item":self.add_good(product,&req.details)?,"spent_bronze":paid,"input_consumed":amount}),
        )
    }
}
