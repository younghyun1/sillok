-- The contentless index is disposable. Canonical text stays in the encrypted
-- projections. Every candidate still passes authorization and literal matching.
CREATE VIRTUAL TABLE search_term USING fts5(search_term_text, tokenize='trigram case_sensitive 1',
    content='', contentless_delete=1, detail=none);
CREATE TABLE search_budget (
    search_budget_singleton INTEGER PRIMARY KEY CHECK(search_budget_singleton=1),
    search_budget_pages INTEGER NOT NULL CHECK(search_budget_pages>=0),
    search_budget_active INTEGER NOT NULL CHECK(search_budget_active IN (0,1))
) STRICT;
INSERT INTO search_budget VALUES(1,0,0);
CREATE TABLE search_delta (
    search_delta_archive_id BLOB NOT NULL,
    search_delta_item_id BLOB NOT NULL,
    CONSTRAINT search_delta_pk PRIMARY KEY(search_delta_archive_id,search_delta_item_id)
) STRICT, WITHOUT ROWID;

-- Use ordinary triggers while trusted_schema is off. Only a top-level
-- statement may write a virtual table or invoke the normalization function.
CREATE TRIGGER search_add AFTER INSERT ON item WHEN (SELECT search_budget_active FROM search_budget) BEGIN
    INSERT INTO search_delta VALUES(new.item_archive_id,new.item_id) ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_change AFTER UPDATE OF item_version,item_title,item_note,item_purpose ON item
    WHEN (SELECT search_budget_active FROM search_budget) BEGIN
    INSERT INTO search_delta VALUES(new.item_archive_id,new.item_id) ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_tag_add AFTER INSERT ON item_tag WHEN (SELECT search_budget_active FROM search_budget) BEGIN
    INSERT INTO search_delta VALUES(new.item_tag_archive_id,new.item_tag_item_id) ON CONFLICT DO NOTHING;
END;
CREATE TRIGGER search_tag_rename AFTER UPDATE ON item_tag WHEN (SELECT search_budget_active FROM search_budget) BEGIN
    INSERT INTO search_delta VALUES(new.item_tag_archive_id,new.item_tag_item_id) ON CONFLICT DO NOTHING;
END;
-- Deletions can only cause extra candidates. Exact matching drops them.
CREATE TRIGGER search_limit AFTER INSERT ON search_delta WHEN (SELECT count(*) FROM search_delta)>1024 BEGIN
    UPDATE search_budget SET search_budget_active=0;
    DELETE FROM search_delta;
END;
UPDATE store_meta SET store_meta_value='7' WHERE store_meta_key='vault_revision';
