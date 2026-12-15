# DROP-U2f6: selected encrypted reader startup (default off)

- `TOR_DROP_U_SELECTED_READER_ENABLED` accepts 0/1, defaults to off, requires authenticated PostgreSQL, PAID grants with s3-paid and a configured s3-free reader.
- One existing PAID S3 client, bucket, keyring and signer supply the selected chapter source (SINGLE or exact PACK Range) and immutable image verifier. No second KEK or SDK configuration.
- Current and saved encrypted FREE text always uses the existing verified same-origin source in selected mode, including open text-only editions. The direct encrypted FREE SINGLE bearer grant is not mounted in that mode.
- PAID and enabled Layer archive handlers retain their existing rights checks; selected text and verified assets are attached as extensions. Legacy FREE reader and independent archive flag are preserved.
- No tariff execution or activation, new migrations, key rotation, deletion or provider writes. Guest-prefix/SEO worker composition and actual binary PG/MinIO browser acceptance remain separate mandatory gates. This flag is not an instruction to enable a deployed server.
