# API Reference

The extraction entry point takes `html`, a base URL, and options, and returns `ExtractionResult`.

## Options

| Option | Default |
| --- | --- |
| only_main_content | true |
| include_tags | empty |

## Returns

Markdown, absolute links in document order, and page metadata. Determinism contract: same bytes, same output. See [the FAQ](https://fixture.nyx.test/docs/faq.html) for edge cases.
