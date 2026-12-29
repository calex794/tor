# Local ASN network estimates

Reviewed 2026-12-29. These are operator estimates of network type, not an
IP reputation feed. A hosted address can belong to a real reader; an ISP
address can host a bot. No classification here grants trust or blocks traffic.
Unknown numbers remain UNKNOWN. MIXED includes combined cloud/content
networks. ORGANIZATION denotes a dedicated business, research, or public
institution network rather than a general access or hosting service.

| ASN | Local estimate | Organization / reference |
| --- | --- | --- |
| 3216 | ISP | [AS3216](https://ipinfo.io/AS3216) |
| 8359 | ISP | [AS8359](https://ipinfo.io/AS8359) |
| 10439 | HOSTING | [AS10439](https://ipinfo.io/AS10439) |
| 12271 | ISP | [AS12271](https://ipinfo.io/AS12271) |
| 12479 | ISP | [AS12479](https://ipinfo.io/AS12479) |
| 12876 | HOSTING | [AS12876](https://ipinfo.io/AS12876) |
| 14618 | HOSTING | [AS14618](https://ipinfo.io/AS14618) |
| 21859 | HOSTING | [AS21859](https://ipinfo.io/AS21859) |
| 25369 | HOSTING | [AS25369](https://ipinfo.io/AS25369) |
| 29182 | HOSTING | [AS29182](https://ipinfo.io/AS29182) |
| 45090 | MIXED | [AS45090](https://ipinfo.io/AS45090) |
| 45102 | HOSTING | [AS45102](https://ipinfo.io/AS45102) |
| 47890 | HOSTING | [AS47890](https://ipinfo.io/AS47890) |
| 48282 | HOSTING | [AS48282](https://ipinfo.io/AS48282) |
| 49392 | HOSTING | [AS49392](https://ipinfo.io/AS49392) |
| 61280 | ORGANIZATION | [AS61280](https://ipinfo.io/AS61280) |
| 132203 | MIXED | [AS132203](https://ipinfo.io/AS132203) |
| 135377 | HOSTING | [AS135377](https://ipinfo.io/AS135377) |
| 136258 | HOSTING | [AS136258](https://ipinfo.io/AS136258) |
| 150436 | HOSTING | [AS150436](https://ipinfo.io/AS150436) |
| 197170 | HOSTING | [AS197170](https://ipinfo.io/AS197170) |
| 197540 | HOSTING | [AS197540](https://ipinfo.io/AS197540) |
| 198610 | HOSTING | [AS198610](https://ipinfo.io/AS198610) |
| 200000 | HOSTING | [AS200000](https://ipinfo.io/AS200000) |
| 209334 | ORGANIZATION | [AS209334](https://ipinfo.io/AS209334) |
| 212171 | HOSTING | [AS212171](https://ipinfo.io/AS212171) |
| 218785 | HOSTING | [AS218785](https://ipinfo.io/AS218785) |

Additional public references:
- [TechTies services](https://tech-ties.net/) and [Cloudflare Radar AS197170](https://radar.cloudflare.com/routing/as197170): transit, leased IP space, and dedicated servers; HOSTING is an estimate, not proof of proxy use.
- [Modat scanning information](https://scanner.modat.io/) and [AS209334 registration](https://ipinfo.io/AS209334): organization network; do not infer that every request from it is a scan.
- [AS61280 registration](https://ipinfo.io/AS61280): organization network; no inference about the actor, motive, or individual requests.
- [Tencent network registration](https://radar.cloudflare.com/routing/as132203) and [AS45090](https://radar.cloudflare.com/routing/as45090): MIXED reflects cloud and content services rather than assuming an individual IP is a cloud host.

Review periodically and keep the JSON map sorted by ASN. The bundled
map works offline; an explicit local --asn-map still replaces the default.
Production logs, individual source addresses and request counts do not
belong in this map or in the repository.
