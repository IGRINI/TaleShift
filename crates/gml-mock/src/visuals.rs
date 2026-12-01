use serde_json::{json, Map, Value};

const PORTRAIT: &str = "Short brown hair and a worn green wool coat with brass buttons.";
const PLACE: &str = "A quiet stone tavern with oak beams and warm lantern light.";
const MAP: &str = "A parchment map showing the town, river, stone bridge and forest roads.";

pub(super) fn reply(system: &str, messages: &Value) -> Option<Map<String, Value>> {
    let checking = system.starts_with("Check the language of the supplied image prompt");
    if !checking
        && !system.starts_with("Write the English text that an image generator will receive")
    {
        return None;
    }
    let input = messages.as_array()?.iter().find(|m| m["role"] == "user")?["content"].as_str()?;
    let data: Value = serde_json::from_str(input).unwrap_or(Value::Null);
    let reply = if checking {
        let candidate = data["candidate"].as_str().unwrap_or(input);
        let body = candidate
            .trim()
            .strip_prefix("Setting: medieval fantasy.")
            .unwrap_or(candidate)
            .trim();
        let body = body.strip_prefix("Gender: male. Visible species: human. Apparent age: adult. Height: average height. Build: stocky.").unwrap_or(body).trim();
        let known = [PORTRAIT, PLACE, MAP].contains(&body);
        json!({"english_only":known, "fits_shot":known})
    } else {
        let shot = data["shot"].as_str()?;
        if system.contains("This is the first, neutral full-body reference") {
            json!({"setting":"medieval fantasy","sex":"male","species":"human","age":"adult",
                "height":"average height","build":"stocky","prompt":PORTRAIT})
        } else {
            let prompt = if shot.contains("map") {
                MAP
            } else if shot.contains("location") || shot.contains("world") {
                PLACE
            } else {
                PORTRAIT
            };
            json!({"setting":"medieval fantasy","prompt":prompt})
        }
    };
    reply.as_object().cloned()
}
