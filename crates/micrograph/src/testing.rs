pub const ROUTE_DOCUMENT: &[u8] = br#"[
    { "type": "header" },
    { "type": "stop", "next": [2] },
    { "type": "stop" },
    { "type": "stop" },
    { "type": "stop" },
    { "type": "detour", "skip": 2, "take": 3 },
    { "type": "detour", "skip": 2, "take": 4 },
    { "type": "route", "starts": [1], "detours": [5] },
    { "type": "route", "starts": [1], "detours": [6] }
]"#;

pub const ROUTES: &str = r#"{
    "name": "routes", "version": 1,
    "typeMember": "type", "inputTypeMember": "kind", "headerType": "header", "overlayType": "overlay", "declarationType": "declaration",
    "rules": {
        "header": "R0", "version": "R0", "record": "R1", "form": "R2", "member": "R3", "target": "R4",
        "emptyList": "R5", "lists": "R5", "blocks": "R6", "shared": "R7", "reachable": "R8"
    },
    "blocks": ["stop", "detour", "route"],
    "kinds": [
        { "name": "stop", "identity": [], "slots": [{ "role": "next", "arity": "set", "target": "stop" }] },
        {
            "name": "detour", "identity": [],
            "slots": [
                { "role": "skip", "arity": "one", "target": "stop" },
                { "role": "take", "arity": "one", "target": "stop" }
            ]
        },
        {
            "name": "route", "identity": [],
            "slots": [
                { "role": "starts", "arity": "ordered", "target": "stop" },
                { "role": "detours", "arity": "set", "target": "detour" }
            ]
        }
    ],
    "roots": "route",
    "nodeRules": [],
    "cycles": { "rule": "R9", "through": [] },
    "references": { "rule": "R9", "forward": [] },
    "walks": {
        "route": {
            "from": "route", "roots": "starts", "step": "next",
            "rewrite": { "slot": "detours", "from": "skip", "to": "take" }
        }
    },
    "subjects": { "route": [{ "block": "route" }], "leg": [{ "block": "route" }, { "walk": "route" }] },
    "lifts": [],
    "extensions": []
}"#;

pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }

    pub fn index(&mut self, bound: usize) -> usize {
        self.below(bound as u64) as usize
    }
}
