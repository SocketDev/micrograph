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
    "typeMember": "type",
    "rules": { "record": "R1", "form": "R2", "member": "R3", "target": "R4" },
    "kinds": [
        {
            "index": 0, "name": "stop", "strings": [], "flagNames": [], "roles": ["next"],
            "forms": [{
                "index": 0, "name": "stop",
                "slots": [{ "role": "next", "name": "next", "arity": "set", "targetKind": 0 }],
                "flags": [], "parse": [{ "slot": 0 }], "required": [], "allowed": ["type", "next"]
            }],
            "defaultForm": 0, "discriminators": []
        },
        {
            "index": 1, "name": "detour", "strings": [], "flagNames": [], "roles": ["skip", "take"],
            "forms": [{
                "index": 0, "name": "detour",
                "slots": [
                    { "role": "skip", "name": "skip", "arity": "one", "targetKind": 0 },
                    { "role": "take", "name": "take", "arity": "one", "targetKind": 0 }
                ],
                "flags": [], "parse": [{ "slot": 0 }, { "slot": 1 }], "required": [],
                "allowed": ["type", "skip", "take"]
            }],
            "defaultForm": 0, "discriminators": []
        },
        {
            "index": 2, "name": "route", "strings": [], "flagNames": [], "roles": ["starts", "detours"],
            "forms": [{
                "index": 0, "name": "route",
                "slots": [
                    { "role": "starts", "name": "starts", "arity": "ordered", "targetKind": 0 },
                    { "role": "detours", "name": "detours", "arity": "set", "targetKind": 1 }
                ],
                "flags": [], "parse": [{ "slot": 0 }, { "slot": 1 }], "required": [],
                "allowed": ["type", "starts", "detours"]
            }],
            "defaultForm": 0, "discriminators": []
        }
    ],
    "walks": [{
        "name": "route", "from": 2, "roots": 0, "step": 0, "node": 0,
        "rewrite": { "slot": 1, "from": 0, "to": 1 }, "cross": null, "unresolved": null
    }],
    "subjects": [
        { "name": "route", "levels": [{ "type": "block", "kind": 2 }], "keys": ["route"] },
        {
            "name": "leg",
            "levels": [{ "type": "block", "kind": 2 }, { "type": "walk", "walk": "route", "kind": 0 }],
            "keys": ["route", "route.route"]
        }
    ],
    "lifts": []
}"#;

pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }
}
