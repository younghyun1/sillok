-- Current task fields, tags and categories. All parent and membership references are scoped.
CREATE TABLE item (
    item_archive_id BLOB NOT NULL REFERENCES archive(archive_id),
    item_id BLOB NOT NULL CHECK(length(item_id)=16),
    item_version BLOB NOT NULL CHECK(length(item_version)=16),
    item_kind TEXT NOT NULL CHECK(item_kind IN ('objective','task')),
    item_title TEXT NOT NULL CHECK(length(item_title) BETWEEN 1 AND 4096),
    item_purpose TEXT CHECK(length(item_purpose) BETWEEN 1 AND 2048),
    item_note TEXT CHECK(length(item_note) BETWEEN 1 AND 2048),
    item_status TEXT NOT NULL CHECK(item_status IN ('open','active','blocked','completed')),
    item_reason TEXT CHECK(length(item_reason) BETWEEN 1 AND 2048),
    item_parent_id BLOB,
    item_created_ms INTEGER NOT NULL,
    item_updated_ms INTEGER NOT NULL,
    item_due TEXT CHECK(item_due IS NULL OR length(item_due) BETWEEN 10 AND 13),
    item_icon TEXT NOT NULL DEFAULT '' CHECK(length(item_icon)<=16),
    item_accent INTEGER CHECK(item_accent BETWEEN 0 AND 16777215),
    item_repository TEXT,
    item_scheduled INTEGER NOT NULL DEFAULT 0 CHECK(item_scheduled IN (0,1)),
    item_lane INTEGER GENERATED ALWAYS AS
        (CASE WHEN item_scheduled THEN 0 WHEN item_due IS NOT NULL THEN 1 ELSE 2 END) VIRTUAL,
    CONSTRAINT item_pk PRIMARY KEY(item_archive_id,item_id),
    CONSTRAINT item_parent_fk FOREIGN KEY(item_archive_id,item_parent_id)
        REFERENCES item(item_archive_id,item_id) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;
CREATE INDEX item_title_idx ON item(item_archive_id,item_title COLLATE NOCASE,item_id);
CREATE INDEX item_parent_idx ON item(item_archive_id,item_parent_id,item_created_ms,item_id);
CREATE INDEX item_status_idx ON item(item_archive_id,item_status,item_updated_ms,item_id);
CREATE INDEX item_due_idx ON item(item_archive_id,item_due,item_id);
CREATE INDEX item_updated_idx ON item(item_updated_ms DESC,item_archive_id,item_id);
CREATE INDEX item_archive_updated_idx ON item(item_archive_id,item_updated_ms DESC,item_id);
CREATE INDEX item_repository_idx ON item(item_repository,item_archive_id);
CREATE INDEX item_trash_idx ON item(item_archive_id,item_updated_ms DESC) WHERE item_reason IS NOT NULL;
CREATE INDEX item_version_idx ON item(item_archive_id,item_version);

CREATE TABLE item_tag (
    item_tag_archive_id BLOB NOT NULL,
    item_tag_item_id BLOB NOT NULL,
    item_tag_name TEXT NOT NULL CHECK(length(item_tag_name) BETWEEN 1 AND 96),
    CONSTRAINT item_tag_pk PRIMARY KEY(item_tag_archive_id,item_tag_item_id,item_tag_name),
    CONSTRAINT item_tag_item_fk FOREIGN KEY(item_tag_archive_id,item_tag_item_id)
        REFERENCES item(item_archive_id,item_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX item_tag_name_idx ON item_tag(item_tag_archive_id,item_tag_name,item_tag_item_id);

CREATE TABLE category (
    category_archive_id BLOB NOT NULL REFERENCES archive(archive_id),
    category_id BLOB NOT NULL CHECK(length(category_id)=16),
    category_version BLOB NOT NULL CHECK(length(category_version)=16),
    category_name TEXT NOT NULL CHECK(length(category_name) BETWEEN 1 AND 96),
    category_icon TEXT NOT NULL CHECK(length(category_icon)<=16),
    category_accent INTEGER CHECK(category_accent BETWEEN 0 AND 16777215),
    category_parent_id BLOB,
    category_position INTEGER NOT NULL,
    CONSTRAINT category_pk PRIMARY KEY(category_archive_id,category_id),
    CONSTRAINT category_parent_fk FOREIGN KEY(category_archive_id,category_parent_id)
        REFERENCES category(category_archive_id,category_id) DEFERRABLE INITIALLY DEFERRED
) STRICT, WITHOUT ROWID;
CREATE INDEX category_parent_idx ON category(category_archive_id,category_parent_id,category_position,category_id);
CREATE INDEX category_name_idx ON category(category_archive_id,category_name,category_id);

CREATE TABLE item_category (
    item_category_archive_id BLOB NOT NULL,
    item_category_item_id BLOB NOT NULL,
    item_category_category_id BLOB NOT NULL,
    CONSTRAINT item_category_pk PRIMARY KEY(item_category_archive_id,item_category_item_id,item_category_category_id),
    CONSTRAINT item_category_item_fk FOREIGN KEY(item_category_archive_id,item_category_item_id)
        REFERENCES item(item_archive_id,item_id) ON DELETE CASCADE,
    CONSTRAINT item_category_category_fk FOREIGN KEY(item_category_archive_id,item_category_category_id)
        REFERENCES category(category_archive_id,category_id) ON DELETE CASCADE
) STRICT, WITHOUT ROWID;
CREATE INDEX item_category_category_idx ON item_category(item_category_archive_id,item_category_category_id,item_category_item_id);

-- Definition lives in the canonical event. Only navigation and ordering fields are projected.
CREATE TABLE saved_view (
    saved_view_archive_id BLOB NOT NULL,
    saved_view_id BLOB NOT NULL CHECK(length(saved_view_id)=16),
    saved_view_position INTEGER NOT NULL,
    saved_view_version BLOB NOT NULL,
    CONSTRAINT saved_view_pk PRIMARY KEY(saved_view_archive_id,saved_view_id),
    CONSTRAINT saved_view_version_fk FOREIGN KEY(saved_view_archive_id,saved_view_version)
        REFERENCES ledger(ledger_archive_id,ledger_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX saved_view_position_idx ON saved_view(saved_view_archive_id,saved_view_position,saved_view_id);
CREATE INDEX saved_view_version_idx ON saved_view(saved_view_archive_id,saved_view_version);

CREATE TABLE draft (
    draft_archive_id BLOB NOT NULL REFERENCES archive(archive_id) ON DELETE CASCADE,
    draft_id BLOB NOT NULL CHECK(length(draft_id)=16),
    draft_modified_ms INTEGER NOT NULL,
    draft_data BLOB NOT NULL CHECK(length(draft_data) BETWEEN 1 AND 65536),
    CONSTRAINT draft_pk PRIMARY KEY(draft_archive_id,draft_id)
) STRICT, WITHOUT ROWID;
CREATE INDEX draft_age_idx ON draft(draft_modified_ms);
