import fs from "node:fs";
import path from "node:path";

export const CHARACTER = "TestExile";
export const CLASS = "Ascendant";
export const BUILD_NAME = "Alpha Demo";
export const POB_NAME = "Demo";
export const CHAT_MARKERS = ["zq-global-hello", "zq-trade-sale", "zq-whisper-hi", "zq-guild-yo", "zq-party-go"];
export const SERVER_IP = "203.0.113.9";
export const NOTICE = "Test system notice.";
export const AREAS = [
  ["G1_1", 1],
  ["G1_2", 2],
  ["G1_3", 3],
  ["G1_4", 4],
  ["G1_5", 5],
  ["G1_6", 6],
  ["G1_7", 7],
  ["G1_8", 8],
  ["G1_9", 8],
  ["G1_11", 10],
  ["G1_12", 11],
];
export const SCENES = { G1_11: "Hunting Grounds", G1_12: "Freythorn", G1_13_1: "Ogham Farmlands", G1_15: "Ogham Manor", G2_town: "The Ardura Caravan", G2_10_1: "Mawdun Quarry" };
export const MINUTE = 60_000;

const pad = (n) => String(n).padStart(2, "0");
export const stamp = (ms) => {
  const d = new Date(ms);
  return `${d.getFullYear()}/${pad(d.getMonth() + 1)}/${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
};

export function logWriter() {
  let counter = 241_000_000;
  const lines = [];
  const at = (ms, body) => {
    counter += 137;
    lines.push(`${stamp(ms)} ${counter} ${(0x3ef232e9 + counter).toString(16)} [INFO Client 4242] ${body}\n`);
  };
  const raw = (ms, body) => lines.push(`${stamp(ms)} ${body}\n`);
  return { at, raw, text: () => lines.join("") };
}

export function areaLines(log, ms, id, level) {
  log.at(ms, `Generating level ${level} area "${id}" with seed ${1_000 + level * 17}`);
  log.at(ms + 1000, `[SCENE] Set Source [${SCENES[id] ?? id}]`);
  log.at(ms + 2000, `[LOADING SCREEN] (${id}) Duration = ${(2.5 + level / 10).toFixed(1)}`);
}

export function clientLog(now) {
  const log = logWriter();
  const stay = (n) => (n + 4) * MINUTE;
  const climb = AREAS.slice(0, -1).reduce((sum, _, index) => sum + stay(index + 1), 0);
  let t = now - climb - 3 * MINUTE;
  log.raw(t, "***** LOG FILE OPENING *****");
  log.at(t + 1000, "User agent: PoE poe2_production/tags/0.5.5h");
  log.at(t + 2000, `Connecting to instance server at ${SERVER_IP}:6112`);
  log.at(t + 3000, "[BuildPlanner] Successfully loaded build 'Demo.build'");
  log.at(t + 4000, "[Item Filter] Finished reloading filter DemoFilter. Result: true");
  log.at(t + 5000, "[WINDOW] Gained focus");
  AREAS.forEach(([id, level], index) => {
    const n = index + 1;
    areaLines(log, t, id, level);
    log.at(t + 20_000, `: ${CHARACTER} (${CLASS}) is now level ${n}`);
    if (n === 2) log.at(t + 25_000, `: ${CHARACTER} has received +10% to Cold Resistance.`);
    if (n === 3) {
      log.at(t + 26_000, ": You have received 2 Passive Skill Points.");
      log.at(t + 30_000, "Renly: Well met, exile.");
      log.at(t + 31_000, `#Pubuser: ${CHAT_MARKERS[0]}`);
      log.at(t + 32_000, `$Tradeuser: ${CHAT_MARKERS[1]}`);
      log.at(t + 33_000, `@From Whisperer: ${CHAT_MARKERS[2]}`);
      log.at(t + 34_000, `&Guildmate: ${CHAT_MARKERS[3]}`);
      log.at(t + 35_000, `%Partymate: ${CHAT_MARKERS[4]}`);
      log.at(t + 36_000, `Connecting to instance server at ${SERVER_IP}:6112`);
    }
    if (n === 4) {
      log.at(t + 30_000, "[WINDOW] Lost focus");
      log.at(t + 90_000, "[WINDOW] Gained focus");
    }
    if (n === 6) log.at(t + 60_000, `: ${CHARACTER} has been slain.`);
    if (n < AREAS.length) t += stay(n);
  });
  log.at(t + 120_000, `Renly: The way ahead is clear.`);
  return { text: log.text(), lastMs: t + 120_000 };
}

export function appendedLog(at, { notice }) {
  const log = logWriter();
  areaLines(log, at, "G1_13_1", 12);
  log.at(at + 3000, `: ${CHARACTER} (${CLASS}) is now level 12`);
  log.at(at + 4000, "Successfully allocated passive skill id: armour6, name: Armour");
  if (notice) {
    log.at(at + 5000, `: ${CHARACTER} has received +5% to Lightning Resistance.`);
    log.at(at + 6000, `: ${NOTICE}`);
  }
  return log.text();
}

export function buildPlannerJson(name = BUILD_NAME) {
  const gems = "Metadata/Items/Gems/";
  return `\ufeff${JSON.stringify({
    name,
    author: "Fixture Author",
    ascendancy: "Warrior1",
    skills: [
      { id: `${gems}SkillGemIceNova`, level_interval: [1, 20], support_skills: [{ id: `${gems}SupportGemChanceToFreeze` }] },
      { id: `${gems}SkillGemMoltenCrash`, level_interval: [4, 30], support_skills: [] },
      { id: `${gems}SkillGemEarthquake`, level_interval: [13, 40], support_skills: [{ id: `${gems}SupportGemFastForward` }] },
    ],
    inventory_slots: [
      {
        inventory_id: "Weapon1",
        level_interval: [1, 40],
        additional_text: "Rattling Sceptre\n1. 10% increased Spell Damage\n2. +20 to maximum Mana",
      },
    ],
    passives: [{ id: "marauder_brute_notable2" }, { id: "stun_threshold7" }, { id: "stun_threshold11" }, { id: "armour14" }],
  })}`;
}

export function pobXml() {
  return `<?xml version="1.0" encoding="UTF-8"?>
<PathOfBuilding2>
  <Build level="40" className="Witch" ascendClassName="None"/>
  <Tree activeSpec="1"><Spec title="Demo" nodes="23570,44871" ascendancyInternalId="nil"><Overrides><AttributeOverride strNodes="" dexNodes="23570" intNodes=""/></Overrides></Spec></Tree>
  <Skills activeSkillSet="1"><SkillSet id="1"><Skill enabled="true"><Gem gemId="Metadata/Items/Gems/SkillGemIceNova" nameSpec="Ice Nova" enabled="true"/></Skill></SkillSet></Skills>
  <Items activeItemSet="1">
    <Item id="1">
Rarity: RARE
Dread Song
Rattling Sceptre
LevelReq: 1
Implicits: 0
10% increased Spell Damage
    </Item>
    <ItemSet id="1"><Slot name="Weapon 1" itemId="1"/></ItemSet>
  </Items>
</PathOfBuilding2>
`;
}

export function writeFixture(root, customLog = null) {
  const dirs = {
    game: path.join(root, "game"),
    docs: path.join(root, "docs"),
    pob: path.join(root, "pob"),
    out: path.join(root, "out"),
  };
  fs.mkdirSync(path.join(dirs.game, "logs"), { recursive: true });
  fs.mkdirSync(path.join(dirs.docs, "BuildPlanner"), { recursive: true });
  fs.mkdirSync(dirs.pob, { recursive: true });
  fs.mkdirSync(dirs.out, { recursive: true });
  const now = Date.now();
  const log = customLog ? { text: customLog(now), lastMs: now } : clientLog(now);
  const clientTxt = path.join(dirs.game, "logs", "Client.txt");
  fs.writeFileSync(clientTxt, log.text);
  fs.writeFileSync(path.join(dirs.docs, "BuildPlanner", "Demo.build"), buildPlannerJson());
  fs.writeFileSync(path.join(dirs.docs, "poe2_production_Config.ini"), "[DISPLAY]\nborderless_windowed_fullscreen=false\nresolution_width=1920\nresolution_height=1080\n[UI]\noutput_all_dialogue_to_chat=true\nitem_filter=DemoConfigFilter\n");
  fs.writeFileSync(path.join(dirs.docs, "DemoLocal.filter"), "Show\n  Rarity Unique\n");
  fs.writeFileSync(path.join(dirs.pob, `${POB_NAME}.xml`), pobXml());
  return { ...dirs, clientTxt, lastMs: log.lastMs };
}

export const cleanEnv = () => Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^WAYOFEXILE_/i.test(name)));
