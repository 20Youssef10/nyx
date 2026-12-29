#!/usr/bin/env python3
"""Generate the frozen Phase 3 Batch 3 F1 suite (60 targets).

Gold values are authored here as source data (the same values used
to render each page); they are never derived from extractor output.
Run from repo root: python3 gen_suite.py <outdir>
"""

import hashlib, json, pathlib, sys

OUT = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "bench/corpora/f1-suite")


def sha(b: bytes) -> str:
    return "sha256:" + hashlib.sha256(b).hexdigest()


def page(title, body, head_extra=""):
    return (
        f'<!DOCTYPE html>\n<html lang="en"><head><meta charset="utf-8">'
        f"<title>{title}</title>{head_extra}</head><body>\n{body}\n</body></html>\n"
    )


def ldjson(obj):
    return f'<script type="application/ld+json">{json.dumps(obj)}</script>'


# ---------------------------------------------------------------- product
def product(i, d):
    v = i % 4
    name, price, sku, avail, rating = (
        d["name"],
        d["price"],
        d["sku"],
        d["availability"],
        d["rating"],
    )
    pf = f"£{price:.2f}"
    warn = "<p>Warranty: 2 years</p>" if i % 3 == 0 else ""
    if v == 0:
        body = (
            f"<main><h1>{name}</h1><dl><dt>Price</dt><dd>{pf}</dd>"
            f"<dt>SKU</dt><dd>{sku}</dd><dt>Availability</dt><dd>{avail}</dd></dl>"
            f"<span>{rating} / 5</span>{warn}</main>"
        )
        gold = {
            "name": name,
            "price": price,
            "sku": sku,
            "availability": avail,
            "rating": rating,
        }
        schema = PRODUCT_SCHEMA
    elif v == 1:
        ld = {
            "@context": "https://schema.org",
            "@type": "Product",
            "name": name,
            "sku": sku,
            "price": price,
            "availability": avail,
        }
        body = (
            f"<main><h1>{name}</h1><dl><dt>Price</dt><dd>{pf}</dd>"
            f"<dt>SKU</dt><dd>{sku}</dd><dt>Availability</dt><dd>{avail}</dd></dl>{warn}</main>"
        )
        gold = {"name": name, "price": price, "sku": sku, "availability": avail}
        schema = PRODUCT_SCHEMA
        return page(name, body, ldjson(ld)), gold, schema
    elif v == 2:
        rows = (
            f"<tr><th>Price</th><td>{pf}</td></tr><tr><th>SKU</th><td>{sku}</td></tr>"
        )
        if d.get("avail"):
            rows += f"<tr><th>Availability</th><td>{avail}</td></tr>"
        body = (
            f"<main><h1>{name}</h1><table>{rows}</table>"
            f"<span>{rating} / 5</span>{warn}</main>"
        )
        gold = {"name": name, "price": price, "sku": sku, "rating": rating}
        if d.get("avail"):
            gold["availability"] = avail
        schema = PRODUCT_SCHEMA
    else:
        body = (
            f'<main><h1>{name}</h1><span class="sku">{sku}</span>'
            f'<span class="price">{pf}</span><p>Availability: {avail}</p>{warn}</main>'
        )
        gold = {"name": name, "price": price, "sku": sku, "availability": avail}
        schema = PRODUCT_SCHEMA
    return page(name, body), gold, schema


PRODUCT_SCHEMA = {
    "type": "object",
    "required": ["name", "price", "sku"],
    "properties": {
        "name": {"type": "string"},
        "price": {"type": "number"},
        "sku": {"type": "string"},
        "availability": {"type": "string"},
        "rating": {"type": "number"},
    },
}


# ---------------------------------------------------------------- article
def article(i, d):
    v = i % 4
    title, author, date, cat = d["title"], d["author"], d["published_at"], d["category"]
    filed = "<p>Filed under: opinions</p>" if i % 4 == 2 else ""
    schema = ARTICLE_SCHEMA
    if v == 0:
        body = (
            f"<main><article><h1>{title}</h1><p>Author: {author}</p>"
            f"<p>Published: {date}</p><dl><dt>Category</dt><dd>{cat}</dd></dl>{filed}</article></main>"
        )
    elif v == 1:
        ld = {
            "@context": "https://schema.org",
            "@type": "Article",
            "headline": title,
            "author": author,
            "datePublished": date,
            "articleSection": cat,
        }
        body = (
            f"<main><article><h1>{title}</h1><p>By {author}</p>"
            f"<p>{date}</p></article></main>"
        )
        schema = dict(ARTICLE_SCHEMA)
        schema["x-jsonld-type"] = "Article"
        schema["properties"] = {
            "title": {"type": "string", "x-jsonld": "headline"},
            "author": {"type": "string"},
            "published_at": {
                "type": "string",
                "format": "date",
                "x-jsonld": "datePublished",
            },
            "category": {"type": "string", "x-jsonld": "articleSection"},
        }
        return (
            page(title, body, ldjson(ld)),
            {"title": title, "author": author, "published_at": date, "category": cat},
            schema,
        )
    elif v == 2:
        body = (
            f"<main><article><h1>{title}</h1>"
            f'<span itemprop="author">{author}</span> '
            f'<span itemprop="datePublished">{date}</span> '
            f'<span itemprop="articleSection">{cat}</span>{filed}</article></main>'
        )
    else:
        body = (
            f"<main><article><h1>{title}</h1><dl>"
            f"<dt>Author</dt><dd>{author}</dd><dt>Date</dt><dd>{date}</dd>"
            f"<dt>Category</dt><dd>{cat}</dd></dl></article></main>"
        )
    return (
        page(title, body),
        {"title": title, "author": author, "published_at": date, "category": cat},
        schema,
    )


ARTICLE_SCHEMA = {
    "type": "object",
    "required": ["title", "author", "published_at"],
    "properties": {
        "title": {"type": "string"},
        "author": {"type": "string"},
        "published_at": {"type": "string", "format": "date"},
        "category": {"type": "string"},
    },
}


# ---------------------------------------------------------------- listing-table
def listing(i, d):
    v = i % 4
    name, price, sku, stock = d["name"], d["price"], d["sku"], d["stock"]
    pf = f"£{price:.2f}"
    schema = dict(LISTING_SCHEMA)
    if v == 0:
        body = (
            f"<main><h1>Catalogue</h1><table><thead><tr><th>Name</th><th>Price</th><th>SKU</th><th>Stock</th></tr></thead>"
            f"<tbody><tr><td>{name}</td><td>{pf}</td><td>{sku}</td><td>{stock}</td></tr>"
            f"<tr><td>Zebra Decoy</td><td>£999.00</td><td>ZZ-9</td><td>None</td></tr></tbody></table></main>"
        )
    elif v == 1:
        body = (
            f"<main><h1>{name}</h1><table>"
            f"<tr><th>Price</th><td>{pf}</td></tr><tr><th>SKU</th><td>{sku}</td></tr>"
            f"<tr><th>Stock</th><td>{stock}</td></tr></table></main>"
        )
    elif v == 2:
        body = (
            f"<main><h1>Catalogue</h1><table><thead><tr><th>SKU</th><th>Name</th><th>Stock</th><th>Price</th></tr></thead>"
            f"<tbody><tr><td>{sku}</td><td>{name}</td><td>{stock}</td><td>{pf}</td></tr>"
            f"<tr><td>ZZ-9</td><td>Zebra Decoy</td><td>None</td><td>£999.00</td></tr></tbody></table></main>"
        )
    else:
        ld = {
            "@context": "https://schema.org",
            "@type": "Product",
            "name": name,
            "sku": sku,
            "price": price,
            "availability": stock,
        }
        body = (
            f"<main><h1>Catalogue</h1><table><thead><tr><th>Name</th><th>Price</th><th>SKU</th><th>Stock</th></tr></thead>"
            f"<tbody><tr><td>{name}</td><td>{pf}</td><td>{sku}</td><td>{stock}</td></tr></tbody></table></main>"
        )
        schema["x-jsonld-type"] = "Product"
        schema["properties"] = {
            "name": {"type": "string"},
            "price": {"type": "number"},
            "sku": {"type": "string"},
            "stock": {"type": "string", "x-jsonld": "availability"},
        }
        return (
            page("Catalogue", body, ldjson(ld)),
            {"name": name, "price": price, "sku": sku, "stock": stock},
            schema,
        )
    return (
        page("Catalogue", body),
        {"name": name, "price": price, "sku": sku, "stock": stock},
        schema,
    )


LISTING_SCHEMA = {
    "type": "object",
    "required": ["name", "price", "sku"],
    "properties": {
        "name": {"type": "string"},
        "price": {"type": "number"},
        "sku": {"type": "string"},
        "stock": {"type": "string"},
    },
}


# ---------------------------------------------------------------- docs
def docs(i, d):
    v = i % 4
    title, version, updated, audience = (
        d["title"],
        d["version"],
        d["updated_at"],
        d["audience"],
    )
    schema = DOCS_SCHEMA
    if v == 1:
        ld = {
            "@context": "https://schema.org",
            "@type": "TechArticle",
            "headline": title,
            "version": version,
            "dateModified": updated,
            "audience": audience,
        }
        body = f"<main><h1>{title}</h1><p>Version {version} guide.</p></main>"
        schema = dict(DOCS_SCHEMA)
        schema["x-jsonld-type"] = "TechArticle"
        schema["properties"] = {
            "title": {"type": "string", "x-jsonld": "headline"},
            "version": {"type": "string"},
            "updated_at": {
                "type": "string",
                "format": "date",
                "x-jsonld": "dateModified",
            },
            "audience": {"type": "string"},
        }
        return (
            page(title, body, ldjson(ld)),
            {
                "title": title,
                "version": version,
                "updated_at": updated,
                "audience": audience,
            },
            schema,
        )
    if v == 3:
        body = (
            f"<main><h1>{title}</h1><dl><dt>Version</dt><dd>{version}</dd>"
            f"<dt>Last updated</dt><dd>{updated}</dd><dt>Audience</dt><dd>{audience}</dd></dl></main>"
        )
    elif v == 2:
        body = (
            f"<main><h1>{title}</h1><p>Version: {version}</p>"
            f"<p>Updated: {updated}</p><p>Audience: {audience}</p></main>"
        )
    else:
        body = (
            f"<main><h1>{title}</h1><dl><dt>Version</dt><dd>{version}</dd>"
            f"<dt>Updated</dt><dd>{updated}</dd><dt>Audience</dt><dd>{audience}</dd></dl></main>"
        )
    return (
        page(title, body),
        {
            "title": title,
            "version": version,
            "updated_at": updated,
            "audience": audience,
        },
        schema,
    )


DOCS_SCHEMA = {
    "type": "object",
    "required": ["title", "version", "updated_at"],
    "properties": {
        "title": {"type": "string"},
        "version": {"type": "string"},
        "updated_at": {"type": "string", "format": "date"},
        "audience": {"type": "string"},
    },
}


# ---------------------------------------------------------------- events
def event(i, d):
    v = i % 4
    title, starts, location, organizer = (
        d["title"],
        d["starts_at"],
        d["location"],
        d["organizer"],
    )
    schema = EVENT_SCHEMA
    ticket = "<p>Tickets: sold out</p>" if i % 5 == 0 else ""
    if v == 1:
        ld = {
            "@context": "https://schema.org",
            "@type": "Event",
            "name": title,
            "startDate": starts,
            "location": location,
            "organizer": organizer,
        }
        body = f"<main><h1>{title}</h1><p>Join us at {location}.</p>{ticket}</main>"
        schema = dict(EVENT_SCHEMA)
        schema["x-jsonld-type"] = "Event"
        schema["properties"] = {
            "title": {"type": "string", "x-jsonld": "name"},
            "starts_at": {"type": "string", "format": "date", "x-jsonld": "startDate"},
            "location": {"type": "string"},
            "organizer": {"type": "string"},
        }
        return (
            page(title, body, ldjson(ld)),
            {
                "title": title,
                "starts_at": starts,
                "location": location,
                "organizer": organizer,
            },
            schema,
        )
    if v == 2:
        body = (
            f"<main><h1>{title}</h1><dl><dt>Starts</dt><dd>{starts}</dd>"
            f"<dt>Venue</dt><dd>{location}</dd><dt>Organizer</dt><dd>{organizer}</dd></dl>{ticket}</main>"
        )
        # "Venue" is a location alias; gold location value is the venue text.
    elif v == 3:
        body = (
            f"<main><h1>{title}</h1><p>Starts: {starts}</p>"
            f"<p>Location: {location}</p><p>Host: {organizer}</p>{ticket}</main>"
        )
    else:
        body = (
            f"<main><h1>{title}</h1><p>Starts: {starts}</p>"
            f"<p>Location: {location}</p><p>Organizer: {organizer}</p>{ticket}</main>"
        )
    return (
        page(title, body),
        {
            "title": title,
            "starts_at": starts,
            "location": location,
            "organizer": organizer,
        },
        schema,
    )


EVENT_SCHEMA = {
    "type": "object",
    "required": ["title", "starts_at", "location"],
    "properties": {
        "title": {"type": "string"},
        "starts_at": {"type": "string", "format": "date"},
        "location": {"type": "string"},
        "organizer": {"type": "string"},
    },
}

# ---------------------------------------------------------------- data
PRODUCTS = [
    ("Trail Boots", 12.50, "TB-100", "In stock", 4.5),
    ("City Mug", 3.75, "CM-210", "In stock", 4.0),
    ("Wool Scarf", 19.99, "WS-330", "Low stock", 4.8),
    ("Desk Lamp", 25.00, "DL-410", "In stock", 3.5),
    ("Travel Kettle", 14.25, "TK-520", "In stock", 4.2),
    ("Notebook Pro", 7.99, "NP-610", "In stock", 4.9),
    ("Garden Trowel", 6.50, "GT-720", "Out of stock", 4.1),
    ("Rain Jacket", 59.95, "RJ-830", "In stock", 4.6),
    ("Pocket Torch", 9.99, "PT-910", "Low stock", 3.9),
    ("Water Bottle", 11.00, "WB-111", "In stock", 4.4),
    ("Camp Stove", 34.50, "CS-121", "In stock", 4.7),
    ("Wool Hat", 16.25, "WH-131", "In stock", 4.3),
]
ARTICLES = [
    ("The Quiet Web", "Ada Marsh", "2026-01-05", "Essays"),
    ("Notes on Rentals", "Ben Okafor", "2026-01-12", "Housing"),
    ("A Field Guide to Moss", "Cleo Hart", "2026-02-02", "Nature"),
    ("Shipping Small Software", "Dan Reyes", "2026-02-19", "Engineering"),
    ("The Night Market", "Elif Demir", "2026-03-03", "Travel"),
    ("How Bridges Are Checked", "Finn Walsh", "2026-03-21", "Infrastructure"),
    ("Letters from the Lab", "Greta Lind", "2026-04-01", "Essays"),
    ("The Reading Room", "Hugo Petit", "2026-04-18", "Books"),
    ("Signals in the Noise", "Ines Costa", "2026-05-06", "Science"),
    ("A Short History of Maps", "Jonas Berg", "2026-05-27", "History"),
    ("The Repair Economy", "Kira Novak", "2026-06-09", "Business"),
    ("Winter Gardens", "Lars Holm", "2026-06-22", "Nature"),
]
LISTINGS = [
    ("Trail Boots", 12.50, "TB-100", "In stock"),
    ("City Mug", 3.75, "CM-210", "In stock"),
    ("Wool Scarf", 19.99, "WS-330", "Low stock"),
    ("Desk Lamp", 25.00, "DL-410", "In stock"),
    ("Travel Kettle", 14.25, "TK-520", "In stock"),
    ("Notebook Pro", 7.99, "NP-610", "In stock"),
    ("Garden Trowel", 6.50, "GT-720", "Out of stock"),
    ("Rain Jacket", 59.95, "RJ-830", "In stock"),
    ("Pocket Torch", 9.99, "PT-910", "Low stock"),
    ("Water Bottle", 11.00, "WB-111", "In stock"),
    ("Camp Stove", 34.50, "CS-121", "In stock"),
    ("Wool Hat", 16.25, "WH-131", "In stock"),
]
DOCSPAGES = [
    ("Getting Started", "1.0", "2026-01-15", "New users"),
    ("API Reference", "2.3", "2026-02-11", "Developers"),
    ("Configuration Guide", "1.4", "2026-03-08", "Operators"),
    ("Scheduling", "3.1", "2026-03-29", "Operators"),
    ("Authentication", "2.0", "2026-04-14", "Developers"),
    ("Exports", "1.2", "2026-05-02", "Analysts"),
    ("Monitors", "4.0", "2026-05-19", "Operators"),
    ("Webhooks", "1.1", "2026-06-05", "Developers"),
    ("Profiles and Vaults", "2.2", "2026-06-18", "Administrators"),
    ("Sessions", "3.3", "2026-07-01", "Developers"),
    ("Live View", "1.0", "2026-07-15", "Support teams"),
    ("Troubleshooting", "5.1", "2026-07-29", "Operators"),
]
EVENTS = [
    ("Winter Market", "2026-12-05", "Harbour Square", "City Council"),
    ("Rust Workshop", "2026-11-14", "Tech Hub", "Code Collective"),
    ("Night Photography Walk", "2026-10-02", "Old Town", "Lens Society"),
    ("Community Garden Day", "2026-09-19", "Riverside Plots", "Garden Association"),
    ("Book Fair", "2026-09-05", "Central Library", "Library Friends"),
    ("Choir Open Rehearsal", "2026-08-23", "St. Anne Hall", "City Choir"),
    ("Farmers Market", "2026-08-08", "Market Green", "Growers Co-op"),
    ("Film Club Screening", "2026-07-25", "The Rex Cinema", "Film Club"),
    ("Astronomy Evening", "2026-07-11", "Hilltop Observatory", "Star Society"),
    ("Marathon Briefing", "2026-06-27", "Sports Centre", "Running Club"),
    ("Craft Fair", "2026-06-13", "Village Hall", "Makers Guild"),
    ("Harvest Festival", "2026-05-30", "Mill Meadow", "Parish Council"),
]


def build():
    targets = []

    def add(cls, idx, html, gold, schema):
        tid = f"{cls}-{idx + 1:02d}"
        rel = f"pages/{cls}/{tid}.html"
        gold_rel = f"gold/{tid}.json"
        targets.append((tid, cls, rel, gold_rel, html, gold, schema))

    for i, (name, price, sku, avail, rating) in enumerate(PRODUCTS):
        d = {
            "name": name,
            "price": price,
            "sku": sku,
            "availability": avail,
            "rating": rating,
            "avail": avail,
        }
        if i == 10:
            d["avail"] = None  # missing-field case: no Availability row, gold omits it
        html, gold, schema = product(i, d)
        add("product-detail", i, html, gold, schema)
    for i, (title, author, date, cat) in enumerate(ARTICLES):
        html, gold, schema = article(
            i, {"title": title, "author": author, "published_at": date, "category": cat}
        )
        add("article", i, html, gold, schema)
    for i, (name, price, sku, stock) in enumerate(LISTINGS):
        html, gold, schema = listing(
            i, {"name": name, "price": price, "sku": sku, "stock": stock}
        )
        add("listing-table", i, html, gold, schema)
    for i, (title, version, updated, audience) in enumerate(DOCSPAGES):
        html, gold, schema = docs(
            i,
            {
                "title": title,
                "version": version,
                "updated_at": updated,
                "audience": audience,
            },
        )
        add("docs-like", i, html, gold, schema)
    for i, (title, starts, location, organizer) in enumerate(EVENTS):
        html, gold, schema = event(
            i,
            {
                "title": title,
                "starts_at": starts,
                "location": location,
                "organizer": organizer,
            },
        )
        add("event-detail", i, html, gold, schema)

    # Training pages: three per class, distinct ids/values, same template
    # families as the suite but disjoint snapshot set (never scored).
    training = []
    train_defs = [
        (
            "product-detail",
            lambda i: product(
                i,
                {
                    "name": f"Training Item {i + 1}",
                    "price": 1.0 + i,
                    "sku": f"TR-{i}",
                    "availability": "In stock",
                    "rating": 4.0,
                    "avail": "In stock",
                },
            ),
        ),
        (
            "article",
            lambda i: article(
                i,
                {
                    "title": f"Training Article {i + 1}",
                    "author": "Train Author",
                    "published_at": "2026-01-01",
                    "category": "Training",
                },
            ),
        ),
        (
            "listing-table",
            lambda i: listing(
                i,
                {
                    "name": f"Training Row {i + 1}",
                    "price": 2.0 + i,
                    "sku": f"TRL-{i}",
                    "stock": "In stock",
                },
            ),
        ),
        (
            "docs-like",
            lambda i: docs(
                i,
                {
                    "title": f"Training Guide {i + 1}",
                    "version": "9.9",
                    "updated_at": "2026-01-02",
                    "audience": "Trainees",
                },
            ),
        ),
        (
            "event-detail",
            lambda i: event(
                i,
                {
                    "title": f"Training Event {i + 1}",
                    "starts_at": "2026-01-03",
                    "location": "Training Hall",
                    "organizer": "Trainers",
                },
            ),
        ),
    ]
    for cls, make in train_defs:
        for i in range(3):
            html, _gold, schema = make(i)
            tid = f"train-{cls}-{i + 1}"
            rel = f"training/{tid}.html"
            training.append(
                {
                    "id": tid,
                    "class": cls,
                    "path": rel,
                    "sha256": sha(html.encode()),
                    "schema": schema,
                }
            )
            dest = OUT / rel
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_bytes(html.encode())

    manifest_targets = []
    for tid, cls, rel, gold_rel, html, gold, schema in targets:
        dest = OUT / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(html.encode())
        gdest = OUT / gold_rel
        gdest.parent.mkdir(parents=True, exist_ok=True)
        gdest.write_text(json.dumps({"fields": gold}, indent=2) + "\n")
        manifest_targets.append(
            {
                "id": tid,
                "class": cls,
                "path": rel,
                "gold": gold_rel,
                "sha256": sha(html.encode()),
                "schema": schema,
            }
        )

    manifest = {
        "suite_id": "nyxbench-f1-suite-v1",
        "scorer": "deterministic-extraction-f1",
        "f1_definition": "f1-definition-v1",
        "frozen_on": "2026-12-27",
        "composition": {
            c: 12
            for c in [
                "product-detail",
                "article",
                "listing-table",
                "docs-like",
                "event-detail",
            ]
        },
        "target_definition": "scalar record per page; listing-table targets the first data row",
        "targets": manifest_targets,
        "training": training,
    }
    (OUT / "targets.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(
        f"wrote {len(manifest_targets)} targets, {len(training)} training pages under {OUT}"
    )


if __name__ == "__main__":
    build()
