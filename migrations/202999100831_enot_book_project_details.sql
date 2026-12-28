-- Editorial project details share the existing project-status revision.
ALTER TABLE books
    ADD COLUMN project_vk_url TEXT NOT NULL DEFAULT ''
        CHECK (char_length(project_vk_url) <= 512),
    ADD COLUMN project_telegram_url TEXT NOT NULL DEFAULT ''
        CHECK (char_length(project_telegram_url) <= 512),
    ADD COLUMN project_comment TEXT NOT NULL DEFAULT ''
        CHECK (char_length(project_comment) <= 500);
