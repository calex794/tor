//! DIRECT-04: real restarted TOR -> signed S3 GET -> WebCrypto.
//! No printing of the temporary bearer URL, DEK or plaintext.
use super::*;
use std::process::Stdio;

pub(super) async fn verify(http: &reqwest::Client, origin: &str, candidate: &TariffCandidate) {
    let chapter = candidate.pinned.chapter_id.get();
    let version = candidate.pinned.version_id.get();
    let page = http
        .get(format!("{origin}/reader/{chapter}"))
        .header(header::ORIGIN, PUBLIC_ORIGIN)
        .send()
        .await
        .unwrap();
    assert_eq!(page.status(), StatusCode::OK);
    let html = page.text().await.unwrap();
    assert!(html.contains("data-free-cipher-origin="));
    assert!(!html.contains("Exact scheduled encrypted text"));

    let response = http
        .get(format!(
            "{origin}/api/v1/chapters/{chapter}/free-cipher-grant?version_id={version}"
        ))
        .header(header::ORIGIN, PUBLIC_ORIGIN)
        .header("sec-fetch-site", "same-origin")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let wire: serde_json::Value = response.json().await.unwrap();
    assert_eq!(wire["schema"], "tor.free-encrypted-single-grant.v1");
    assert_eq!(wire["chapter_id"], chapter.to_string());
    assert_eq!(wire["version_id"], version.to_string());
    assert_eq!(
        wire["plaintext_sha256"],
        hex::encode(candidate.plaintext_sha256)
    );
    assert_eq!(
        wire["content"]["object_sha256"],
        hex::encode(candidate.encrypted().object.sha256_ciphertext)
    );

    // A real S3 response, not the same-origin source or a mock ciphertext.
    const VERIFY: &str = r#"
const {readFileSync}=require('node:fs');
const {webcrypto,createHash}=require('node:crypto');
const {gunzipSync}=require('node:zlib');
const norm=x=>Buffer.from(x,'base64url');
(async()=>{
  const {content:c,plaintext_sha256:sha}=JSON.parse(readFileSync(0,'utf8'));
  const url=new URL(c.ciphertext_url);
  if(url.origin!=='http://127.0.0.1:9000'||!url.pathname.endsWith('.enc'))throw 0;
  const r=await fetch(url);
  if(!r.ok||r.redirected)throw 0;
  const bytes=Buffer.from(await r.arrayBuffer());
  if(createHash('sha256').update(bytes).digest('hex')!==c.object_sha256)throw 0;
  if(c.cipher!=='AES-256-GCM'||c.codec!=='gzip')throw 0;
  const key=await webcrypto.subtle.importKey('raw',norm(c.dek_b64u),'AES-GCM',false,['decrypt']);
  const clear=gunzipSync(Buffer.from(await webcrypto.subtle.decrypt(
    {name:'AES-GCM',iv:norm(c.nonce_b64u),additionalData:norm(c.aad_b64u)},key,bytes)));
  if(createHash('sha256').update(clear).digest('hex')!==sha||
     !clear.equals(Buffer.from('Exact scheduled encrypted text')))throw 0;
})().catch(()=>process.exitCode=1);
"#;
    let passed = tokio::task::spawn_blocking(move || {
        let mut child = Command::new("timeout")
            .args(["-k", "5s", "30s", "node", "-e", VERIFY])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        {
            let mut input = child.stdin.take().unwrap();
            serde_json::to_writer(&mut input, &wire).unwrap();
        }
        child.wait().unwrap().success()
    })
    .await
    .unwrap();
    assert!(
        passed,
        "scheduled opened edition must decrypt directly from S3"
    );
}
