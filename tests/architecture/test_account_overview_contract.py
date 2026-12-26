"""PROFILE-V5 static guard: the overview cannot become another menu."""
from collections import Counter
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import urlsplit
import unittest

TEMPLATES = Path(__file__).resolve().parents[2] / "crates/web/templates"


def normalized(text):
    return " ".join(text.casefold().split()).rstrip(":.!")


class OverviewParser(HTMLParser):
    def __init__(self, source):
        super().__init__(convert_charrefs=True)
        self.paths = []
        self.headings = []
        self.h1_count = 0
        self.labels = []
        self.heading = None
        self.feed(source)
        self.close()

    def handle_starttag(self, tag, attrs):
        if tag == "a":
            href = dict(attrs).get("href") or ""
            url = urlsplit(href)
            if href.startswith("/") and not url.netloc:
                self.paths.append(url.path.rstrip("/") or "/")
        if tag in {"h1", "h2", "h3", "h4", "h5", "h6"}:
            self.heading = []
            self.h1_count += tag == "h1"

    def handle_data(self, data):
        label = normalized(data)
        if label:
            self.labels.append(label)
        if self.heading is not None:
            self.heading.append(data)

    def handle_endtag(self, tag):
        if tag in {"h1", "h2", "h3", "h4", "h5", "h6"} and self.heading is not None:
            label = normalized(" ".join(self.heading))
            if label:
                self.headings.append(label)
            self.heading = None


def audit(overview, navigation):
    main, menu = OverviewParser(overview), OverviewParser(navigation)
    errors = set()
    routes = set(menu.paths) | {"/catalog"}
    if routes.intersection(main.paths):
        # Context-specific actions belong to the actor-scoped renderer.
        # An unconditional link in the overview template is just navigation.
        errors.add("duplicate-section-route")
    if any(n > 1 for n in Counter(menu.paths).values()):
        errors.add("duplicate-menu-route")
    if main.h1_count != 1:
        errors.add("overview-heading-count")
    if any(n > 1 for n in Counter(main.headings).values()):
        errors.add("duplicate-heading")
    redundant = {
        "личный кабинет", "кабинет", "мои разделы", "основное",
        "сейчас", "чтение", "работа с книгами", "вы вошли как",
        "учётная запись активна",
        "чтение, библиотека и работа с книгами — в одном месте",
    }
    if redundant.intersection(main.labels + menu.labels):
        errors.add("redundant-label")
    return errors


class AccountOverviewContract(unittest.TestCase):
    def test_real_templates(self):
        main = (TEMPLATES / "me.html").read_text(encoding="utf-8")
        menu = (TEMPLATES / "account_nav.html").read_text(encoding="utf-8")
        self.assertEqual(set(), audit(main, menu))

    def test_detects_regressions_even_when_classes_and_labels_change(self):
        menu = '<nav><a href="/me/books">Мои книги</a></nav>'
        good = '<h1><!--DISPLAY_NAME--></h1><h2>Продолжить чтение</h2>'
        self.assertEqual(set(), audit(good, menu))
        self.assertIn("duplicate-section-route", audit(
            good + '<article class="different"><a href="/me/books/?x=1#top">Автору</a></article>', menu))
        self.assertIn("duplicate-section-route", audit(good + '<a href="/catalog">Найти книгу</a>', menu))
        self.assertIn("duplicate-menu-route", audit(good, menu + '<a href="/me/books?x=1">Книги</a>'))
        self.assertIn("duplicate-heading", audit(good + '<h3>Продолжить чтение:</h3>', menu))
        self.assertIn("overview-heading-count", audit(good + '<h1>Обзор</h1>', menu))
        self.assertIn("redundant-label", audit(good + '<span>Личный кабинет</span>', menu))
        self.assertIn("redundant-label", audit(good, '<div>Мои разделы</div>' + menu))
        self.assertEqual(set(), audit(good + '<a href="/read/123#p-4">Книга</a>', menu))


if __name__ == "__main__":
    unittest.main()
