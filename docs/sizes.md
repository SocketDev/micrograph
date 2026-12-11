# Sizes

MicroSBOM micrographs and macrographs against CycloneDX and SPDX.

<!-- sizes 58a9033f7ba42a16 bc8c05fcbeb18b4b -->
| Input | micrograph | macrograph | CycloneDX JSON | CycloneDX XML | SPDX JSON | SPDX tag-value |
|---|---:|---:|---:|---:|---:|---:|
| [minikube 1.23.1](https://raw.githubusercontent.com/CycloneDX/cyclonedx-gomod/d304d8972498c45eaa8c3ba4eb2fc7946f56a0ab/examples/mod_minikube-v1.23.1.bom.json) (cyclonedx-gomod, a development build) | 83.9 kB / 13.6 kB | 103.2 kB / 14.0 kB | 147.2 kB / 15.0 kB | 211.9 kB / 15.5 kB | *128.5 kB / 6.3 kB* | *103.5 kB / 6.5 kB* |
| [juice-shop 14.1.1](https://raw.githubusercontent.com/CycloneDX/cyclonedx-node-npm/06fa12e65ddfaea6fc17ebaf99ce0a99e412e8e4/demo/juice-shop/example-results/flat/bom.1.6.json) (cyclonedx-npm 3.1.0) | 1.21 MB / 137.9 kB | 1.36 MB / 139.0 kB | 1.45 MB / 145.2 kB | 2.07 MB / 147.6 kB | *496.3 kB / 21.9 kB* | *437.2 kB / 22.8 kB* |
| [camel 4.25.0-SNAPSHOT](https://raw.githubusercontent.com/apache/camel/53a79d98d8f97af2990b85b53a983da2fc9f6c1a/camel-sbom/camel-sbom.json) (cyclonedx-maven-plugin 2.9.3) | 4.96 MB / 1.17 MB | 5.68 MB / 1.20 MB | 6.86 MB / 1.23 MB | 8.92 MB / 1.24 MB | *2.57 MB / 89.3 kB* | *2.02 MB / 92.4 kB* |
| [spdx-gradle-plugin 0.14.0](https://raw.githubusercontent.com/spdx/spdx-gradle-plugin/209e21f5ba0ea15b0b260f71b18d86c5ce554949/example.spdx.json) (spdx-gradle-plugin) | 26.1 kB / 4.6 kB | 30.0 kB / 4.4 kB | *13.3 kB / 1.3 kB* | *17.9 kB / 1.4 kB* | 31.2 kB / 4.3 kB | 27.3 kB / 4.2 kB |

Raw / brotli quality 11. JSON without whitespace; XML by cyclonedx-cli 0.33.1, tag-value by SPDX tools-java 2.0.7; italic: the other format, carrying each package's name, version and purl.
<!-- /sizes -->
