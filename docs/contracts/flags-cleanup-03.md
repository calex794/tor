# FLAGS-CLEANUP-03: strict dependent preparation

Existing automatic product/worker defaults are preserved. Do not remove
emergency overrides just because normal startup does not need them.

When explicitly enabling DROP-U, both guest-prefix and chapter SEO
preparation are required by the worker. Before this change operators
had to independently set both derivative flags to 1. Now omission
under that exact tariff request selects the same strict preparation.
This is not generic default-on SEO. Explicit 0 is not overridden and
the dependent runtime cannot start. Existing fully explicit profiles
and tariff-disabled profiles keep their behavior.

The VPS guard applies the same effective SEO selection and still
requires a reviewed render generation, public SEO policy, FREE S3
bucket and origin. The application still validates feature support,
authentication, provider/schema, encryption and the prepared workers
before starting tariff changes. No SEO HTTP-ready flag, guest policy
pilot, purchase, PACK cutover or notification delivery is inferred.

The live disposable PG/S3 process witness now boots the shortened
DROP-U profile with the old paid author selector and both derivative
selectors omitted, checks actual openings, and refuses either explicit
derivative stop. Existing isolated guard negative cases for missing
keys and disabled dependencies stay enforced. Standalone prewarming
remains explicit; the independent guest reading pilot's approval is
unchanged.

Both derivative names remain useful optional overrides; there are still
25 canonical non-alias names in the catalog (28 accepted for backward
compatibility). The normal DROP-U profile needs two fewer explicit
assignments than CLEANUP-02 and three fewer than the old profile.
Do not claim these flags were physically removed. No production config,
migration, storage or public SEO change in this package.
