export const RECORD_EXAMPLE = `{
  "spec": "micro-sbom",
  "version": 1,
  "k": [
    {"i":"pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar"},
    {"i":"pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"},
    {"i":"pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"},
    {"i":"pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar"},
    {"i":"pkg:maven/org.example/a@1.0"}
  ],
  "d": [
    {"p":1},
    {"d":[0],"p":2},
    {"d":[1],"p":3},
    {"d":[1],"m":0},
    {"p":0},
    {"d":[4],"p":2}
  ],
  "r": [
    {"f":1,"t":5}
  ],
  "g": [
    {"d":[1],"n":"main"},
    {"d":[2,3],"n":"main","r":[0]},
    {"d":[1],"n":"test"}
  ],
  "m": [
    {"d":[0,2],"k":"org.example:a","p":4},
    {"d":[1],"k":"org.example:b"},
    {"k":"org.example:parent"}
  ],
  "w": [
    {"m":[2,0,1],"r":2}
  ],
  "p": [
    {"s":"pom.xml","t":"maven","w":[0]}
  ],
  "o": [
    {"a":[0],"e":[[0]],"n":"declarations","s":[],"u":6},
    {"e":[961],"n":"declarations//end","s":[],"u":1},
    {"e":["a/pom.xml"],"n":"declarations//file","s":[],"u":1},
    {"e":[812],"n":"declarations//start","s":[],"u":1},
    {"e":[[2],[0],[1]],"n":"definedAt","s":[],"u":3},
    {"e":["a/pom.xml","b/pom.xml","pom.xml"],"n":"definedAt//file","s":[],"u":3},
    {"e":[[0,1]],"n":"environment","s":[],"u":1},
    {"e":["java","maven"],"n":"environment//key","s":[],"u":2},
    {"e":["21.0.3","3.9.9"],"n":"environment//value","s":[],"u":2},
    {"e":[0],"n":"producer","s":[],"u":1},
    {"e":["example-tool"],"n":"producer/name","s":[],"u":1},
    {"e":["1.0.0"],"n":"producer/version","s":[],"u":1}
  ]
}
`

export const RECORD_EXAMPLE_MACROGRAPH = `{
  "spec": "micro-sbom",
  "encoding": "macrograph",
  "version": 1,
  "producers": [
    {
      "tool": "maven",
      "source": "pom.xml",
      "workspaces": [
        {
          "root": "org.example:parent",
          "members": [
            {
              "key": "org.example:parent",
              "overlays": { "definedAt": [{ "file": "pom.xml" }] }
            },
            {
              "key": "org.example:a",
              "package": { "id": "pkg:maven/org.example/a@1.0" },
              "dependencyGroups": [
                { "name": "main", "direct": [1] },
                { "name": "test", "direct": [1] }
              ],
              "overlays": { "definedAt": [{ "file": "a/pom.xml" }] },
              "dependencies": [
                {
                  "dependency": 1,
                  "overlays": {
                    "declarations": [
                      { "end": 961, "file": "a/pom.xml", "start": 812 }
                    ]
                  }
                }
              ]
            },
            {
              "key": "org.example:b",
              "dependencyGroups": [
                {
                  "name": "main",
                  "direct": [2, 3],
                  "replacements": [{ "from": 1, "to": 5 }]
                }
              ],
              "overlays": { "definedAt": [{ "file": "b/pom.xml" }] }
            }
          ],
          "dependencies": [
            {
              "package": {
                "id": "pkg:maven/com.google.guava/failureaccess@1.0.2?type=jar"
              }
            },
            {
              "package": {
                "id": "pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"
              },
              "dependsOn": [0]
            },
            {
              "package": {
                "id": "pkg:maven/com.google.jimfs/jimfs@1.3.0?type=jar"
              },
              "dependsOn": [1]
            },
            { "member": "org.example:a", "dependsOn": [1] },
            {
              "package": {
                "id": "pkg:maven/com.google.guava/failureaccess@1.0.1?type=jar"
              }
            },
            {
              "package": {
                "id": "pkg:maven/com.google.guava/guava@33.0.0-jre?type=jar"
              },
              "dependsOn": [4]
            }
          ],
          "overlays": { "environment": { "java": "21.0.3", "maven": "3.9.9" } }
        }
      ],
      "overlays": { "producer": { "name": "example-tool", "version": "1.0.0" } }
    }
  ]
}
`

export const RECORD_EXAMPLE_AFFECTS = `  {"h":true,"n":"example.advisory","v":{"properties":{"aliases":{"items":{"type":"string"},"type":"list"},"id":{"type":"string"},"summary":{"type":"string"}},"required":["id","summary"],"type":"object"}},
  {"n":"example.affects","r":true,"s":"package","u":[0],"v":{"ref":"example.advisory"}},
  {"d":0,"e":["EX-2026-1","EX-2026-2"],"n":"example.advisory/id","s":[],"u":2},
  {"d":0,"e":["A flaw in failureaccess before 1.0.3","A flaw in guava 33"],"n":"example.advisory/summary","s":[],"u":2},
  {"a":[0,1,1],"d":1,"e":[[0],[0],[1]],"n":"example.affects","s":[],"u":5}
  `
