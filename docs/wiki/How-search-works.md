# How search works

## In short

Search asks four questions at once and mixes the answers: which sentences contain these words, which notes do, which topics match, and, if you enabled it, which passages mean something similar.

```mermaid
flowchart TD
    q["What you type"] --> n["Normalize"]
    n --> l["Sentences<br/>with every word"]
    n --> no["Notes<br/>with every word"]
    n --> t["Topics<br/>with that name"]
    q -.->|"if enabled"| e["Passages with<br/>a similar meaning"]
    l --> m["Merge, best first"]
    no --> m
    t --> m
    e -.-> m
    m --> r["Results"]
```

## Matching words

The same Persian word can be typed in several ways. The letter ی exists as two different characters, half-spaces come and go, and digits have three forms. The app therefore stores each sentence twice, once as it is shown and once normalized: lower case, one form per letter, no diacritics or half-spaces, plain digits. Your search is normalized the same way and compared with the second copy.

A sentence must contain every word you typed. It scores higher if the words are next to each other in that order, and higher still if they match a whole word. Results keep a map back to the original text, so the highlight lands on the right letters.

This is a plain scan of the text, with no index to build or repair.

## Matching meaning

This is the part that needs OpenRouter. When you enable semantic search for a recording:

1. The app groups its sentences into passages of about 450 characters, at most six sentences.
2. It sends them to an embedding model, which returns a list of numbers for each one.
3. It stores the numbers in the library.

When you search, only your search text is sent. The app compares its numbers with the stored ones on your computer and keeps passages with a similarity of at least 0.45. If you are offline, this part returns nothing and the rest still works.

## Related moments

With an index, the app compares the numbers of your sentence's passage with all others. It skips the sentences right around it, since neighbors are always similar. Nothing is sent, because the numbers are already there.

Without one, it compares words. A word that is rare in your library counts more than a common one, a method called TF-IDF. Sharing "photorespiration" says more than sharing "today".

## Where it is in the code

| File | What it does |
|---|---|
| [`search.rs`](../../crates/wwta-core/src/search.rs) | All four searches, merging and related moments |
| [`text.rs`](../../crates/wwta-core/src/text.rs) | `normalize_for_search` and highlights |
| [`ai.rs`](../../src-tauri/src/ai.rs) | `index_embeddings` and `semantic_search` |

## Every detail

The developer reference goes deeper: [Data and search](Data-and-search-reference.md).
