"""Isolated synthetic signed Range proof. No provider credentials or real data.

Never log URLs, request/response headers, bodies, or exception messages.
Direct HTTP(S), no redirect/proxy, fixed maximum response size.
"""
import hashlib
import http.client
import json
import re
import sys
import time
from urllib.parse import parse_qs, urlsplit


def require(condition, label):
    if not condition:
        raise AssertionError(label)


def validate_destination(wire):
    url = urlsplit(wire["url"])
    endpoint = urlsplit(wire["endpoint"])
    bucket, key = wire["bucket"], wire["key"]
    style = wire["addressing"]
    require(wire["method"] == "GET", "sdk_method")
    require(style in ("path", "virtual-host"), "addressing_style")
    require(not endpoint.username and not endpoint.password and
            endpoint.path in ("", "/") and not endpoint.query and
            not endpoint.fragment, "base_endpoint")
    require(re.fullmatch(
        r"private/encrypted-packs/[a-f0-9]{8}(?:-[a-f0-9]{4}){3}-[a-f0-9]{12}\.bin",
        key) is not None, "synthetic_pack_key")
    if endpoint.scheme == "https":
        require(endpoint.netloc == "storage.yandexcloud.net" and
                re.fullmatch(r"tor-fnd02-probe-[a-z0-9]{8,40}", bucket),
                "isolated_yandex_bucket")
    else:
        require(endpoint.scheme == "http" and
                endpoint.hostname in ("127.0.0.1", "localhost") and
                endpoint.port is not None and
                bucket == "tor-private-pack-direct-ci" and style == "path",
                "isolated_minio_endpoint")
    host = endpoint.netloc
    path = f"/{bucket}/{key}"
    if style == "virtual-host":
        host = f"{bucket}.{host}"
        path = f"/{key}"
    require(url.scheme == endpoint.scheme and url.netloc == host
            and not url.username and not url.password and not url.fragment
            and url.path == path, "sdk_destination")
    return url


def self_test_destination():
    bucket = "tor-fnd02-probe-01abc234"
    key = "private/encrypted-packs/bd000000-0000-4000-8000-000000000004.bin"
    base = "https://storage.yandexcloud.net"
    path = dict(method="GET", endpoint=base, bucket=bucket, key=key,
                addressing="path", url=f"{base}/{bucket}/{key}?synthetic=1")
    virtual = dict(path, addressing="virtual-host",
                   url=f"https://{bucket}.storage.yandexcloud.net/{key}?synthetic=1")
    local = dict(path, endpoint="http://127.0.0.1:9000",
                 bucket="tor-private-pack-direct-ci",
                 url=f"http://127.0.0.1:9000/tor-private-pack-direct-ci/{key}?synthetic=1")
    for valid in (path, virtual, local):
        validate_destination(valid)
    for invalid in (
        dict(virtual, url=path["url"]),
        dict(path, url=virtual["url"]),
        dict(virtual, url=virtual["url"].replace("https:", "http:")),
        dict(virtual, url=virtual["url"].replace(".net/", ".net.example.invalid/")),
        dict(virtual, url=virtual["url"].replace(".net/", ".net:444/")),
        dict(virtual, url=virtual["url"].replace(bucket, "tore")),
        dict(virtual, bucket="tore",
             url=f"https://tore.storage.yandexcloud.net/{key}?synthetic=1"),
        dict(virtual, url=virtual["url"].replace("/private/", "/other/")),
        dict(virtual, endpoint="https://example.invalid"),
        dict(local, addressing="virtual-host"),
    ):
        try:
            validate_destination(invalid)
        except AssertionError:
            continue
        raise AssertionError("invalid_destination_accepted")
    print("PACK_DIRECT_ADDRESS_SCOPE_PASS positive=3 negative=10", flush=True)


def run(wire):
    url = validate_destination(wire)
    start, end, total = wire["start"], wire["end"], wire["total"]
    expected = bytes.fromhex(wire["allowed"])
    correct = f"bytes={start}-{end}"
    signed = parse_qs(url.query, strict_parsing=True)
    require(signed.get("X-Amz-Algorithm") == ["AWS4-HMAC-SHA256"],
            "sigv4_algorithm")
    # Reject extra required headers: this first browser candidate uses only
    # Range, with Host supplied by the HTTP client. A URL alone is insufficient.
    require(signed.get("X-Amz-SignedHeaders") == ["host;range"],
            "range_not_cryptographically_signed")
    require([(name.lower(), value) for name, value in wire["headers"]]
            == [("range", correct)], "sdk_required_headers")
    target = url.path + "?" + url.query

    def request(label, headers, method="GET", path=target, allow_exact=False,
                require_exact=False, forbidden=(400, 403, 416)):
        connection_type = (http.client.HTTPSConnection if url.scheme == "https"
                           else http.client.HTTPConnection)
        conn = connection_type(url.hostname, port=url.port, timeout=8)
        try:
            conn.putrequest(method, path, skip_accept_encoding=True)
            for name, value in headers:
                conn.putheader(name, value)
            conn.endheaders()
            response = conn.getresponse()
            status = response.status
            # A success must be exactly the allowed bytes, not just 206.
            if (require_exact or allow_exact) and status == 206:
                require(response.getheader("Content-Range") ==
                        f"bytes {start}-{end}/{total}", label + "_content_range")
                require(response.getheader("Content-Length") ==
                        str(len(expected)), label + "_length")
                require(response.getheader("Content-Encoding") is None,
                        label + "_encoding")
                body = response.read(total + 1)
                require(body == expected, label + "_bytes")
                require(hashlib.sha256(body).hexdigest() == wire["sha256"],
                        label + "_digest")
                print(f"PACK_DIRECT_CASE {label} status=206 exact=1", flush=True)
                return
            require(not require_exact and status in forbidden, label + "_unexpected_status")
            # Deliberately do not read/log an XML error or a wrong 2xx body.
            print(f"PACK_DIRECT_CASE {label} status={status} denied=1", flush=True)
        finally:
            conn.close()

    right = [("Range", correct)]
    request("exact", right, require_exact=True)
    require(wire["mode"] in ("full", "expiry", "positive"), "probe_mode")
    if wire["mode"] == "positive":
        return
    if wire["mode"] == "expiry":
        time.sleep(12)
        request("expired", right, forbidden=(403,))
        return
    request("unsigned_full", [], path=url.path, forbidden=(403,))
    request("unsigned_range", right, path=url.path, forbidden=(403,))
    request("missing_range", [])
    request("neighbor_left", [("Range", f"bytes=0-{start - 1}")], forbidden=(403,))
    request("neighbor_right", [("Range", f"bytes={end + 1}-{total - 1}")],
            forbidden=(403,))
    request("expanded_range", [("Range", f"bytes={start - 1}-{end + 1}")],
            forbidden=(403,))
    request("full_range", [("Range", f"bytes=0-{total - 1}")], forbidden=(403,))
    request("open_ended_range", [("Range", f"bytes={start}-")], forbidden=(403,))
    request("suffix_range", [("Range", f"bytes=-{len(expected)}")], forbidden=(403,))
    request("multi_range", [("Range", correct + f",0-{start - 1}")])
    # Preserve the stricter #2208 requirement: reject conflicting duplicates
    # in both orders, even if a particular provider returns the allowed frame.
    other = ("Range", f"bytes=0-{start - 1}")
    request("duplicate_range_first", right + [other])
    request("duplicate_range_last", [other] + right)
    request("query_override", right, path=target + "&range=bytes%3D0-1")
    request("query_without_header", [], path=target + "&range=bytes%3D0-1")
    request("part_number", right, path=target + "&partNumber=1")
    request("if_range_etag", right + [("If-Range", '"not-the-current-etag"')],
            allow_exact=True)
    request("if_range_date", right + [("If-Range", "Thu, 01 Jan 1970 00:00:00 GMT")],
            allow_exact=True)
    request("changed_method", right, method="HEAD")
    # A final positive after the negative controls rules out blanket denial,
    # expiry or a transient endpoint outage masquerading as range security.
    request("exact_replay", right, require_exact=True)


if __name__ == "__main__":
    try:
        if sys.argv[1:] == ["--self-test-destination"]:
            self_test_destination()
        else:
            require(not sys.argv[1:], "unexpected_arguments")
            run(json.load(sys.stdin))
    except AssertionError as error:
        # Only constant case labels from require(), never external text.
        print("PACK_DIRECT_REJECTED", error, flush=True)
        sys.exit(1)
    except Exception as error:
        print("PACK_DIRECT_TRANSPORT_FAILED", type(error).__name__, flush=True)
        sys.exit(1)
