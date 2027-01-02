/* UI-01: test first-paint preferences without external DOM packages. */
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const source = fs.readFileSync(
  path.join(__dirname, "../crates/web/assets/tor-appearance.js"), "utf8"
);

function boot(value, storageBroken = false) {
  const attributes = {};
  const handlers = {};
  const events = {};
  let stored = value;
  const panel = {
    hidden: true,
    querySelectorAll() { return []; },
    addEventListener(kind, handler) { events[kind] = handler; },
    contains() { return true; },
    querySelector() { return null; }
  };
  const document = {
    documentElement: { dataset: attributes },
    addEventListener(kind, handler) {
      // A real DOM retains multiple listeners for the same event. Keep
      // the original first-paint assertions running alongside search init.
      const previous = handlers[kind];
      handlers[kind] = (...args) => {
        if (previous) previous(...args);
        handler(...args);
      };
    },
    getElementById() { return null; },
    querySelectorAll() { return []; },
    querySelector() { return panel; }
  };
  const window = {
    localStorage: {
      getItem() { if (storageBroken) throw Error("blocked"); return stored; },
      setItem(_, next) { if (storageBroken) throw Error("blocked"); stored = next; }
    },
    addEventListener(kind, handler) { handlers["window:" + kind] = handler; }
  };
  vm.runInNewContext(source, { window, document });
  return { attributes, handlers, events, panel, getStored: () => stored };
}

test("defaults preserve the real homepage and system theme", () => {
  const run = boot(null);
  assert.deepEqual({ ...run.attributes }, {
    torStyle: "showcase", torTheme: "system",
    torDensity: "normal", torCatalog: "grid"
  });
  run.handlers.DOMContentLoaded();
  assert.equal(run.panel.hidden, false);
});

test("persisted choices are applied before DOMContentLoaded", () => {
  const run = boot(JSON.stringify({
    style: "minimal", theme: "dark", density: "compact", catalog: "list"
  }));
  assert.equal(run.attributes.torStyle, "minimal");
  assert.equal(run.attributes.torTheme, "dark");
  assert.equal(run.attributes.torCatalog, "list");
});

test("unknown, malformed and hostile values are ignored", () => {
  for (const input of [
    "{", JSON.stringify({ style: "<img>", theme: "evil", density: 999 }),
    JSON.stringify(["minimal", "dark"])
  ]) {
    const run = boot(input);
    assert.equal(run.attributes.torStyle, "showcase");
    assert.equal(run.attributes.torTheme, "system");
  }
});

test("blocked localStorage cannot break page rendering", () => {
  const run = boot(null, true);
  assert.equal(run.attributes.torStyle, "showcase");
  run.handlers.DOMContentLoaded();
  assert.equal(run.panel.hidden, false);
});

test("a valid choice updates presentation, not the page content", () => {
  const run = boot(null);
  run.handlers.DOMContentLoaded();
  const button = { dataset: { torSetting: "theme", torValue: "light" } };
  run.events.click({ target: { closest() { return button; } } });
  assert.equal(run.attributes.torTheme, "light");
  assert.equal(JSON.parse(run.getStored()).theme, "light");
  const bad = { dataset: { torSetting: "theme", torValue: "<script>" } };
  run.events.click({ target: { closest() { return bad; } } });
  assert.equal(run.attributes.torTheme, "light");
});

test("library uses common color tokens across system and manual palettes", () => {
  const css = fs.readFileSync(
    path.join(__dirname, "../crates/web/assets/newboo-library.css"), "utf8"
  );
  const base = fs.readFileSync(
    path.join(__dirname, "../crates/web/assets/newboo-port.css"), "utf8"
  );
  const manual = fs.readFileSync(
    path.join(__dirname, "../crates/web/assets/tor-appearance.css"), "utf8"
  );
  const inherited = ["primary-color", "text-muted", "border-color",
    "text-main", "bg-surface", "bg-secondary"];
  for (const name of inherited) {
    assert(base.includes("--" + name + ":"), name + " requires a default");
    assert(!css.includes("var(--" + name + ","),
      name + " must not fall back to legacy green styling");
  }
  assert(css.includes("color: var(--tor-danger-ink)"));
  assert(!css.includes("color: #9d4039"));
  assert(base.includes("--tor-danger-ink: #9d4039;"));
  assert(base.includes("--tor-danger-ink: #fca5a5;"));
  const light = manual.split(':root[data-tor-theme="light"] {')[1].split("}")[0];
  const dark = manual.split(':root[data-tor-theme="dark"] {')[1].split("}")[0];
  assert(light.includes("--tor-danger-ink: #9d4039"));
  assert(dark.includes("--tor-danger-ink: #fca5a5"));
  // Illustrated book covers remain intentionally independent of UI tokens.
  assert(css.includes("linear-gradient(140deg, #315b4c"));
});

test("private library layout variants are CSS-only and keep all book links", () => {
  const css = fs.readFileSync(
    path.join(__dirname, "../crates/web/assets/newboo-library.css"), "utf8"
  );
  for (const mode of ["compact", "cards"]) {
    assert(css.includes('data-tor-library-layout="' + mode + '"'));
  }
  assert(css.includes(".library-display-controls a[aria-current"));
  assert(!css.includes("display: none; /* hide unauthorized books */"));
});

// UI-05 is part of the existing mandatory appearance test entrypoint.
require('./tor_home_order.test.cjs');


test("UI-06: real books appear immediately after compact search; promo and home ordering survive", () => {
  const home = fs.readFileSync(
    path.join(__dirname, "../crates/web/templates/home.html"), "utf8"
  );
  const rust = fs.readFileSync(
    path.join(__dirname, "../crates/web/src/pages/public_catalog.rs"), "utf8"
  );
  const css = fs.readFileSync(
    path.join(__dirname, "../crates/web/assets/tor-appearance.css"), "utf8"
  );
  assert(home.includes("<!--HOME_PROMO_STRIP-->"));
  assert(home.includes("<!--EDITORIAL_PROMOTION-->"));
  assert(home.includes('data-tor-home-blocks'));
  const layout = fs.readFileSync(
    path.join(__dirname, "../crates/web/templates/layout.html"), "utf8"
  );
  assert.equal((layout.match(/role="search"/g) || []).length, 1);
  assert(layout.includes('id="tor-header-search"'));
  assert(layout.indexOf('id="tor-header-search"') < layout.indexOf("<!--PAGE_CONTENT-->"));
  assert(!home.includes('role="search"'));
  assert(!css.includes(".home-search"));
  assert(home.includes('data-tor-home-block="latest"'));
  assert(!home.includes("HOME_SPOTLIGHT"));
  assert(!home.includes('class="home-special"'));
  assert(!rust.includes("home_spotlight::render_observed"));
  assert(rust.includes("recent_genre_links(books)"));
  assert(css.includes("UI-06: content-first public homepage"));
  assert(css.includes(':root[data-tor-style="library"] .home-genre-navigation'));
});

test("UI-07: catalog and book detail keep working content without decorative intro", () => {
  const catalog = fs.readFileSync(
    path.join(__dirname, "../crates/web/templates/catalog.html"), "utf8"
  );
  const book = fs.readFileSync(
    path.join(__dirname, "../crates/web/templates/book_detail.html"), "utf8"
  );
  const css = fs.readFileSync(
    path.join(__dirname, "../crates/web/assets/tor-appearance.css"), "utf8"
  );
  assert(catalog.includes('id="catalog-title"'));
  assert(!catalog.includes("Библиотека платформы"));
  assert(!catalog.includes("Ищите книги по названию"));
  assert(catalog.indexOf("<!--SEARCH_FORM-->") < catalog.indexOf("<!--PUBLIC_BOOKS-->"));
  for (const slot of ["<!--SEARCH_FORM-->", "<!--ACTIVE_FILTERS-->",
    "<!--PUBLIC_BOOKS-->", "<!--PAGINATION-->"]) assert(catalog.includes(slot));
  assert(!book.includes('class="book-hero-card__kicker"'));
  assert(book.includes('class="breadcrumbs__current" aria-current="page"'));
  for (const slot of ["<!--BOOK_TITLE-->", "<!--BOOK_COVER-->",
    "<!--PRIMARY_ACTION-->", "<!--CHAPTERS-->", "<!--EDITORIAL_PROMOTION-->"])
    assert(book.includes(slot));
  assert(css.includes("UI-07: compact public catalog and book detail"));
  const v14 = fs.readFileSync(
    path.join(__dirname, "../crates/web/assets/newboo-book-detail.css"), "utf8"
  );
  assert(book.includes("book-detail-v14"));
  assert(css.includes(":root .book-detail-page:not(.book-detail-v14) .book-hero-card__title"));
  assert(!css.includes(":root .book-detail-page .book-hero-card__title"),
    "legacy title styles must not override the approved V14 layout");
  assert.match(v14, /\.book-detail-v14 \.book-hero-card__title\s*\{[^}]*font-size:\s*var\(--tor-type-book\)/);
});


test("UI-08: compact author surfaces keep all server actions and safeguards", () => {
  const read = name => fs.readFileSync(path.join(__dirname,
    "../crates/web/templates/" + name), "utf8");
  const books = read("author_books.html");
  const workspace = read("author_book_workspace.html");
  const creation = read("author_new_book.html");
  const css = fs.readFileSync(path.join(__dirname,
    "../crates/web/assets/tor-appearance.css"), "utf8");
  assert(books.includes('class="me-page author-workspace author-books-page"'));
  assert(!books.includes('ui-page-header__kicker'));
  assert(!books.includes("Главы, настройки и публикация ваших книг."));
  for (const slot of ["<!--ACCOUNT_NAVIGATION-->", "<!--BOOK_FILTERS-->",
    "<!--BOOK_LIST-->", "<!--BOOK_PAGINATION-->", "<!--BOOK_TOTAL-->"])
    assert(books.includes(slot), "missing books slot: " + slot);
  assert(!books.includes("<!--LAYER_SECTION-->"), "Layer must not be embedded in My Books");
  assert(!books.includes("<!--BOOK_COUNT-->"));
  const rust = name => fs.readFileSync(path.join(__dirname,
    "../crates/web/src/" + name), "utf8");
  const ownerList = rust("author_pages/owned_book_list.rs");
  const listNavigation = rust("author_pages/owned_book_list/navigation.rs");
  const cardMetrics = rust("author_pages/owned_book_list/card_metrics.rs");
  const canonical = rust("book_follow_page/owner_preview.rs");
  const accountNavigation = rust("pages/account/workspace.rs");
  for (const marker of ['name="q"', 'name="status"', 'name="before"',
    'name="role"', 'name="snapshot"', 'name="page_size"',
    'escape_html(&page.search)', 'escape_html(&spec.search)'])
    assert(listNavigation.includes(marker), "missing list navigation contract: " + marker);
  for (const marker of ['/chapters/new', '/chapters/import',
    '/books/{id}#book-state', 'escape_html(&book.title)', 'nav.bulk_ids.contains(&book.id)',
    'uploads_enabled && owner'])
    assert(ownerList.includes(marker), "missing owner list contract: " + marker);
  assert(cardMetrics.includes("owner-book-date"));
  assert(canonical.includes('/me/books/{book}/settings/delete'),
    "the canonical state page preserves the deletion-status action");
  assert(!ownerList.includes('/settings/delete'), "no duplicate deletion action in the list");
  assert(read("author_layers.html").includes("<!--LAYER_LIST-->"));
  assert(read("account_nav.html").includes("<!--LAYER_NAV_LINK-->"));
  assert(accountNavigation.includes('if can_manage_layers || layer_page'));
  assert(accountNavigation.includes('href="/me/layers"'));
  assert(!ownerList.includes("Управлять книгой"));
  assert(books.includes("<!--CREATE_BOOK_ACTION-->"));
  assert(!books.includes('href="/me/books/new"'), "ungranted template must not expose creation");
  assert(ownerList.includes('if crate::header_nav::can_create_books()'));
  assert(ownerList.includes('href="/me/books/new"'));
  assert(!workspace.includes("Кабинет автора · управление книгой"));
  assert(!workspace.includes("Дополнительные возможности"));
  for (const slot of ["<!--ACCOUNT_NAVIGATION-->", "<!--BOOK_TITLE-->",
    "<!--BOOK_STATE-->", "<!--STATE_NOTE-->", "<!--CHAPTER_LIST-->",
    "<!--PUBLICATION_ACTION-->", "<!--PREPARATION_PANEL-->",
    "<!--AGE_SETTINGS_LINK-->", "<!--EXTRA_PANELS-->"]) assert(workspace.includes(slot));
  assert(workspace.includes('href="/me/books/<!--BOOK_ID-->/chapters/new"'));
  assert(workspace.includes('id="author-book-settings"'));
  assert(creation.includes('author-new-book-page'));
  assert(creation.includes("Новая книга будет сохранена как личный черновик"));
  for (const slot of ['method="post"', 'action="/me/books"',
    'name="csrf_token"', 'name="command_key"', 'required maxlength="200"'])
    assert(creation.includes(slot));
  assert(css.includes("UI-08: author books, workspace and new-book form"));
  assert(css.includes(":root .author-books-page .author-workspace__book"));
  assert(css.includes(":root .author-book-workspace .author-book-workspace__hero"));
  assert(css.includes(":root .author-new-book-page .author-editor__panel"));
});


test("UI-MOB-01: one mobile account navigation keeps native groups, links and safe logout", () => {
  const css = fs.readFileSync(path.join(__dirname,
    "../crates/web/assets/account-ui.css"), "utf8");
  const nav = fs.readFileSync(path.join(__dirname,
    "../crates/web/templates/account_nav.html"), "utf8");
  const layout = fs.readFileSync(path.join(__dirname,
    "../crates/web/templates/layout.html"), "utf8");
  // The shared mobile rules now apply to both the reader and author cabinet.
  // An author-only override would recreate inconsistent navigation geometry.
  assert.match(css, /@media \(max-width:800px\)\s*\{\s*\.account-sidebar\s*\{[^}]*position:relative;[^}]*padding:8px;[^}]*\}\s*\.account-sidebar__header\s*\{\s*display:none;\s*\}/);
  assert(!/\.author-workspace\s+\.(?:account-sidebar|account-nav-)[\w-]*/.test(css));
  assert(css.includes(".account-sidebar .dashboard-nav__item { min-height:44px; padding:9px; }"));
  assert(!nav.includes("<details"), "desktop groups are headings, not disclosures");
  assert(!nav.includes("<summary"));
  assert.equal((nav.match(/class="dashboard-nav__group-label"/g) || []).length, 2);
  assert(css.includes("max-height:calc(100dvh - 40px)"));
  assert(css.includes("scrollbar-gutter:stable"));
  assert(css.includes(".account-sidebar .account-nav-icon"));
  assert(css.includes(".account-nav-unread"));
  assert(css.includes(".workspace-nav-toggle__input:not(:checked) ~ :is(.admin-shell__nav,.dashboard-nav) { display:none; }"));
  assert(!css.includes(".account-sidebar__logout"));
  assert(nav.includes('aria-label="Меню личного кабинета"'));
  assert(!nav.includes('action="/logout"'));
  assert(!nav.includes('account-sidebar__logout'));
  assert(css.includes('.account-sidebar .workspace-nav-toggle__label { grid-column:1/-1;'));
  assert(!nav.includes('href="/me/books/new"'), "creation belongs in page actions");
  for (const link of ['/me/books', '/me/library', '/me/settings'])
    assert(nav.includes('href="' + link + '"'));
  assert(nav.includes("<!--AUTHOR_STATS_NAV_LINK-->"));
  assert(nav.includes("<!--AUTHOR_FINANCE_NAV_LINK-->"));
  assert(!nav.includes('href="/me/finance"'));
  assert(layout.includes("<!--HEADER_DESKTOP_AUTH-->"));
});

test("UI-H05: private overview uses server facts and bounded continuation links", () => {
  const read = relative => fs.readFileSync(path.join(__dirname, "../"+relative), "utf8");
  const home = read("crates/web/templates/me.html");
  const handler = read("crates/web/src/auth/account_home.rs");
  const reader = read("crates/web/src/pages/account/overview_metrics.rs");
  const author = read("crates/web/src/pages/account/overview_author.rs");
  const resume = read("crates/web/src/pages/account/account_resume.rs");
  const work = read("crates/web/src/pages/account/overview_work.rs");
  const css = read("crates/web/assets/account-ui.css");
  for (const marker of ["<!--ACCOUNT_READER_METRICS-->", "<!--ACCOUNT_AUTHOR_METRICS-->", "<!--ACCOUNT_WORK_METRICS-->"]) {
    assert.equal(home.split(marker).length,2);
    assert(handler.includes(marker));
  }
  for(const name of ["reader_wallet_balance", "navigation_counts", "home_unread_chapters",
    "workspace_overview_opens", "overview_income", "workspace_overview_queue", "open_issue_summary"]) assert(handler.includes(name));
  assert(handler.includes("sections.has_books"));
  assert(handler.includes("sections.has_income_history"));
  assert(handler.includes("tokio::join!"));
  assert(reader.includes('unwrap_or("Недоступно")'));
  assert(reader.includes("crate::pc_amount::amount"));
  assert(author.includes("if opens.is_none() && income.is_none()"));
  assert(author.includes("[7, 14, 30, 90]"));
  assert(author.includes('method="get" action="/me"'));
  assert(author.includes("i128::from"));
  assert(author.includes('class="me-income-values"'));
  assert(author.includes("escape_html(day)"));
  assert(!author.includes("<script"));
  assert(resume.includes("HOME_RESUME_LIMIT: usize = 3"));
  assert(resume.includes("shown.insert"));
  assert(css.includes(".me-home-metrics"));
  assert(css.includes(".me-income-graph"));
  for (const route of ["schedule=enabled&amp;refresh=1", "reserve=lt3&amp;sort=reserve", "status=moderation&amp;refresh=1", "/issues?status=open"]) assert(work.includes(route));
  assert(work.includes("count > 0"));
  assert(work.includes("escape_html(&book.title)"));
  assert(work.includes('name="issues_before"'));
  assert(css.includes(".me-home-work"));
});

test("UI-H05 settings dirty guard tracks only marked preference forms", () => {
  const fragment = source.slice(source.indexOf("// BEGIN ACCOUNT_SETTINGS_DIRTY"),
    source.indexOf("// END ACCOUNT_SETTINGS_DIRTY"));
  assert(fragment.includes("data-settings-save-form"));
  const events = {};
  const listeners = new Set();
  const makeForm = (value, draft = false) => {
    const form = { value, save: {disabled:false}, handlers:{},
      querySelector: () => form.save,
      hasAttribute: () => draft,
      addEventListener: (key, fn) => { form.handlers[key] = fn; } };
    return form;
  };
  const profile = makeForm("name");
  const prefs = makeForm("daily");
  const revoke = makeForm("password-is-not-tracked");
  let allow = false;
  const document = {
    addEventListener: (key, fn) => { events[key] = fn; },
    querySelectorAll: selector => selector.includes("[data-settings-save-form]") ?
      [profile,prefs] : [profile,prefs,revoke]
  };
  const window = {
    addEventListener: (name, fn) => { if(name==="beforeunload") listeners.add(fn); },
    removeEventListener: (name, fn) => { if(name==="beforeunload") listeners.delete(fn); },
    confirm: () => allow
  };
  const FormData = function(form) {
    assert.notEqual(form,revoke);
    return [["value",form.value]];
  };
  vm.runInNewContext(fragment,{document,window,FormData});
  events.DOMContentLoaded();
  assert(profile.save.disabled && prefs.save.disabled && !revoke.save.disabled);
  assert.equal(listeners.size,0);
  profile.value="new name"; profile.handlers.input();
  assert.equal(profile.save.disabled,false);
  assert.equal(listeners.size,1);
  profile.value="name"; profile.handlers.change();
  assert.equal(profile.save.disabled,true);
  assert.equal(listeners.size,0);
  profile.value="draft"; profile.handlers.input();
  let cancelled=false;
  revoke.handlers.submit({defaultPrevented:false,preventDefault:()=>{cancelled=true;}});
  assert(cancelled);
  assert.equal(listeners.size,1);
  allow=true;
  profile.handlers.submit({defaultPrevented:false,preventDefault:()=>{throw Error("own save blocked");}});
  assert.equal(listeners.size,0);
});

// BUILD-AGE is covered by the same mandatory test entrypoint.
require('./admin_build_age.test.cjs');
