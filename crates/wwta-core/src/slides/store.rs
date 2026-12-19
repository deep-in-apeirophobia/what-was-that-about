//! Slides in the library database (tables `slides`, `slide_appearances`, `slide_scans`).

use anyhow::{anyhow, Result};
use rusqlite::{params, Connection, OptionalExtension, Row};

use super::{Appearance, Crop, Slide, SlideScan};
use crate::db::Db;

fn slide_from_row(r: &Row) -> rusqlite::Result<Slide> {
    Ok(Slide {
        id: r.get("id")?,
        recording_id: r.get("recording_id")?,
        idx: r.get("idx")?,
        image_path: r.get("image_path")?,
        width: r.get("width")?,
        height: r.get("height")?,
        hash: r.get("hash")?,
        origin: r.get("origin")?,
        hidden: r.get::<_, i64>("hidden")? != 0,
        appearances: vec![],
        created_at: r.get("created_at")?,
    })
}

/// One slide on screen at a time: every appearance of the recording ends no later than the
/// next one starts (whichever slide that is), so nothing said is counted under two slides.
/// Detected slides never overlap; this settles slides the user added among them, after an
/// addition or a rescan. Appearances that start together (a slide captured again at the
/// moment it came up) are left alone.
fn end_at_next_start(conn: &Connection, recording_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE slide_appearances AS a SET \"end\" = ( \
             SELECT MIN(b.start) FROM slide_appearances b \
             WHERE b.recording_id = a.recording_id AND b.start > a.start) \
         WHERE a.recording_id = ?1 AND \"end\" > ( \
             SELECT MIN(b.start) FROM slide_appearances b \
             WHERE b.recording_id = a.recording_id AND b.start > a.start)",
        [recording_id],
    )?;
    Ok(())
}

/// Number the recording's slides in order of first appearance.
fn renumber(conn: &Connection, recording_id: &str) -> Result<()> {
    conn.execute(
        "UPDATE slides SET idx = (SELECT COUNT(*) FROM slides o WHERE o.recording_id = slides.recording_id AND \
         ((SELECT MIN(start) FROM slide_appearances WHERE slide_id = o.id), o.created_at, o.id) < \
         ((SELECT MIN(start) FROM slide_appearances WHERE slide_id = slides.id), slides.created_at, slides.id)) \
         WHERE recording_id = ?1",
        [recording_id],
    )?;
    Ok(())
}

fn insert_slide(conn: &Connection, s: &Slide) -> Result<()> {
    conn.execute(
        "INSERT INTO slides (id, recording_id, idx, image_path, width, height, hash, origin, hidden, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            s.id,
            s.recording_id,
            s.idx,
            s.image_path,
            s.width,
            s.height,
            s.hash,
            s.origin,
            s.hidden as i64,
            s.created_at
        ],
    )?;
    for a in &s.appearances {
        conn.execute(
            "INSERT INTO slide_appearances (slide_id, recording_id, start, end) VALUES (?1,?2,?3,?4)",
            params![s.id, s.recording_id, a.start, a.end],
        )?;
    }
    Ok(())
}

impl Db {
    fn slide_appearances(&self, slide_id: &str) -> Result<Vec<Appearance>> {
        let mut st = self.conn.prepare(
            "SELECT start, end FROM slide_appearances WHERE slide_id = ?1 ORDER BY start",
        )?;
        let rows = st.query_map([slide_id], |r| {
            Ok(Appearance {
                start: r.get(0)?,
                end: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Replace the detected slides of a recording (slides added by hand stay). Returns the
    /// image paths of the slides that were removed.
    pub fn replace_detected_slides(
        &mut self,
        scan: &SlideScan,
        slides: &[Slide],
    ) -> Result<Vec<String>> {
        let rid = &scan.recording_id;
        let tx = self.conn.transaction()?;
        let old: Vec<String> = {
            let mut st = tx.prepare(
                "SELECT image_path FROM slides WHERE recording_id = ?1 AND origin = 'detected'",
            )?;
            let v = st
                .query_map([rid], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            v
        };
        tx.execute(
            "DELETE FROM slides WHERE recording_id = ?1 AND origin = 'detected'",
            [rid],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO slide_scans (recording_id, crop, source, frames, created_at) VALUES (?1,?2,?3,?4,?5)",
            params![
                rid,
                scan.crop.map(|c| serde_json::to_string(&c).unwrap_or_default()),
                scan.source,
                scan.frames,
                scan.created_at
            ],
        )?;
        for s in slides {
            insert_slide(&tx, s)?;
        }
        // slides the user added run until the next slide again, wherever the new scan put it
        // (each was cut at the next slide of the old scan); then they take turns
        tx.execute(
            "UPDATE slide_appearances SET \"end\" = MAX(\"end\", COALESCE( \
                 (SELECT duration_sec FROM recordings WHERE id = ?1), \
                 (SELECT MAX(\"end\") FROM slide_appearances WHERE recording_id = ?1))) \
             WHERE recording_id = ?1 \
               AND slide_id IN (SELECT id FROM slides WHERE recording_id = ?1 AND origin = 'manual')",
            [rid],
        )?;
        end_at_next_start(&tx, rid)?;
        renumber(&tx, rid)?;
        tx.commit()?;
        let kept: std::collections::HashSet<String> =
            slides.iter().map(|s| s.image_path.clone()).collect();
        Ok(old.into_iter().filter(|p| !kept.contains(p)).collect())
    }

    /// Replace the slides that came with the recording (origin `imported`, e.g. BigBlueButton's
    /// own slide list). Detected and hand-added slides stay; returns the removed image paths.
    pub fn replace_imported_slides(
        &mut self,
        recording_id: &str,
        slides: &[Slide],
    ) -> Result<Vec<String>> {
        let tx = self.conn.transaction()?;
        let old: Vec<String> = {
            let mut st = tx.prepare(
                "SELECT image_path FROM slides WHERE recording_id = ?1 AND origin = 'imported'",
            )?;
            let v = st
                .query_map([recording_id], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            v
        };
        tx.execute(
            "DELETE FROM slides WHERE recording_id = ?1 AND origin = 'imported'",
            [recording_id],
        )?;
        for s in slides {
            insert_slide(&tx, s)?;
        }
        end_at_next_start(&tx, recording_id)?;
        renumber(&tx, recording_id)?;
        tx.commit()?;
        Ok(old)
    }

    pub fn slides(&self, recording_id: &str) -> Result<Vec<Slide>> {
        let mut st = self
            .conn
            .prepare("SELECT * FROM slides WHERE recording_id = ?1 ORDER BY idx, created_at")?;
        let mut slides: Vec<Slide> = st
            .query_map([recording_id], slide_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        for s in &mut slides {
            s.appearances = self.slide_appearances(&s.id)?;
        }
        Ok(slides)
    }

    pub fn slide(&self, id: &str) -> Result<Slide> {
        let mut s = self
            .conn
            .query_row("SELECT * FROM slides WHERE id = ?1", [id], slide_from_row)
            .optional()?
            .ok_or_else(|| anyhow!("slide not found"))?;
        s.appearances = self.slide_appearances(id)?;
        Ok(s)
    }

    pub fn slide_scan(&self, recording_id: &str) -> Result<Option<SlideScan>> {
        Ok(self
            .conn
            .query_row(
                "SELECT * FROM slide_scans WHERE recording_id = ?1",
                [recording_id],
                |r| {
                    let crop: Option<String> = r.get("crop")?;
                    Ok(SlideScan {
                        recording_id: r.get("recording_id")?,
                        crop: crop.and_then(|c| serde_json::from_str::<Crop>(&c).ok()),
                        source: r.get("source")?,
                        frames: r.get("frames")?,
                        created_at: r.get("created_at")?,
                    })
                },
            )
            .optional()?)
    }

    /// Add a slide the user captured. It takes over from the slide that was on screen when it
    /// starts, and gives way to the next one (see [`end_at_next_start`]).
    pub fn add_slide(&self, s: &Slide) -> Result<Slide> {
        // all or nothing: a failed add leaves no slide without its times
        let tx = self.conn.unchecked_transaction()?;
        insert_slide(&tx, s)?;
        end_at_next_start(&tx, &s.recording_id)?;
        renumber(&tx, &s.recording_id)?;
        tx.commit()?;
        self.slide(&s.id)
    }

    pub fn set_slide_hidden(&self, id: &str, hidden: bool) -> Result<Slide> {
        self.conn.execute(
            "UPDATE slides SET hidden = ?2 WHERE id = ?1",
            params![id, hidden as i64],
        )?;
        self.slide(id)
    }

    /// Delete a slide; returns its image path.
    pub fn delete_slide(&self, id: &str) -> Result<Option<String>> {
        let found: Option<(String, String, String)> = self
            .conn
            .query_row(
                "SELECT image_path, recording_id, origin FROM slides WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let appearances = self.slide_appearances(id)?;
        let tx = self.conn.unchecked_transaction()?;
        // a slide the user added gives its time back to the slide it cut short
        if let Some((_, rid, origin)) = &found {
            if origin == "manual" {
                for a in appearances {
                    tx.execute(
                        "UPDATE slide_appearances SET \"end\" = ?3 \
                         WHERE recording_id = ?1 AND slide_id != ?4 AND \"end\" = ?2",
                        params![rid, a.start, a.end, id],
                    )?;
                }
            }
        }
        tx.execute("DELETE FROM slides WHERE id = ?1", [id])?;
        if let Some((_, rid, _)) = &found {
            // ...but never past the next slide (one that starts where the capture did)
            end_at_next_start(&tx, rid)?;
            renumber(&tx, rid)?;
        }
        tx.commit()?;
        Ok(found.map(|f| f.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{now_iso, Recording, RecordingStatus};

    fn rec(db: &Db) {
        db.insert_recording(&Recording {
            id: "r".into(),
            title: "t".into(),
            source_path: "/v.mp4".into(),
            audio_path: "/v.mp4".into(),
            playback_wav_path: None,
            duration_sec: Some(100.0),
            created_at: now_iso(),
            updated_at: now_iso(),
            status: RecordingStatus::Ready,
            model_id: None,
            error: None,
            segment_count: 0,
            has_analysis: false,
            tags: vec![],
            blurb: None,
            language: None,
        })
        .unwrap();
    }

    fn slide(id: &str, origin: &str, apps: &[(f64, f64)]) -> Slide {
        Slide {
            id: id.into(),
            recording_id: "r".into(),
            idx: 0,
            image_path: format!("/img/{id}.jpg"),
            width: 1280,
            height: 720,
            hash: "ff".into(),
            origin: origin.into(),
            hidden: false,
            appearances: apps
                .iter()
                .map(|&(start, end)| Appearance { start, end })
                .collect(),
            created_at: now_iso(),
        }
    }

    #[test]
    fn relinking_follows_the_file_played() {
        let db = Db::open_in_memory().unwrap();
        rec(&db);
        // played from the original: both move
        db.relink_source("r", "/moved/v.mp4", false).unwrap();
        let r = db.recording("r").unwrap();
        assert_eq!(
            (r.source_path.as_str(), r.audio_path.as_str()),
            ("/moved/v.mp4", "/moved/v.mp4")
        );
        // played from a library copy: it stays, unless it's gone too
        db.conn
            .execute(
                "UPDATE recordings SET audio_path = '/lib/v.mp4' WHERE id = 'r'",
                [],
            )
            .unwrap();
        db.relink_source("r", "/again/v.mp4", false).unwrap();
        assert_eq!(db.recording("r").unwrap().audio_path, "/lib/v.mp4");
        db.relink_source("r", "/again/v.mp4", true).unwrap();
        assert_eq!(db.recording("r").unwrap().audio_path, "/again/v.mp4");
    }

    #[test]
    fn imported_slides_survive_scans() {
        let mut db = Db::open_in_memory().unwrap();
        rec(&db);
        db.replace_imported_slides(
            "r",
            &[
                slide("i1", "imported", &[(0.0, 12.0), (30.0, 45.0)]),
                slide("i2", "imported", &[(18.0, 30.0)]),
            ],
        )
        .unwrap();
        // a scan of the screen share (12–18 s) adds to them and replaces only detected slides
        let scan = SlideScan {
            recording_id: "r".into(),
            crop: None,
            source: "bbb-deskshare".into(),
            frames: 10,
            created_at: now_iso(),
        };
        for _ in 0..2 {
            db.replace_detected_slides(&scan, &[slide("d", "detected", &[(12.0, 18.0)])])
                .unwrap();
        }
        let ids: Vec<_> = db.slides("r").unwrap().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["i1", "d", "i2"]);
        assert_eq!(db.slide("i1").unwrap().appearances[1].end, 45.0);
        // importing again replaces the imported ones only
        let removed = db
            .replace_imported_slides("r", &[slide("i3", "imported", &[(0.0, 12.0)])])
            .unwrap();
        assert_eq!(removed, ["/img/i1.jpg", "/img/i2.jpg"]);
        let ids: Vec<_> = db.slides("r").unwrap().into_iter().map(|s| s.id).collect();
        assert_eq!(ids, ["i3", "d"]);
    }

    #[test]
    fn rescans_keep_manual_slides_and_order_by_first_appearance() {
        let mut db = Db::open_in_memory().unwrap();
        rec(&db);
        let scan = SlideScan {
            recording_id: "r".into(),
            crop: Some(Crop {
                x: 0.0,
                y: 0.1,
                w: 0.8,
                h: 0.8,
            }),
            source: "video".into(),
            frames: 100,
            created_at: now_iso(),
        };
        db.replace_detected_slides(
            &scan,
            &[
                slide("a", "detected", &[(50.0, 60.0)]),
                slide("b", "detected", &[(0.0, 10.0), (70.0, 80.0)]),
            ],
        )
        .unwrap();
        db.add_slide(&slide("m", "manual", &[(20.0, 30.0)]))
            .unwrap();
        let ids: Vec<_> = db
            .slides("r")
            .unwrap()
            .iter()
            .map(|s| (s.id.clone(), s.idx))
            .collect();
        assert_eq!(ids, vec![("b".into(), 0), ("m".into(), 1), ("a".into(), 2)]);
        assert_eq!(db.slide("b").unwrap().appearances.len(), 2);
        assert_eq!(db.slide_scan("r").unwrap().unwrap().crop, scan.crop);
        // a slide added while another is up cuts that one short
        db.add_slide(&slide("m2", "manual", &[(75.0, 80.0)]))
            .unwrap();
        let b = db.slide("b").unwrap().appearances;
        assert_eq!(
            (b[0].start, b[0].end, b[1].start, b[1].end),
            (0.0, 10.0, 70.0, 75.0)
        );
        db.delete_slide("m2").unwrap();

        let removed = db
            .replace_detected_slides(&scan, &[slide("c", "detected", &[(15.0, 45.0)])])
            .unwrap();
        assert_eq!(removed.len(), 2);
        // the manual slide at 20 s still cuts short the detected one it replaced
        let c = db.slide("c").unwrap().appearances;
        assert_eq!((c[0].start, c[0].end), (15.0, 20.0));
        // and a slide the rescan found inside the manual one's time ends it
        db.replace_detected_slides(
            &scan,
            &[
                slide("c", "detected", &[(15.0, 25.0)]),
                slide("d", "detected", &[(25.0, 40.0)]),
            ],
        )
        .unwrap();
        let m = db.slide("m").unwrap().appearances;
        assert_eq!((m[0].start, m[0].end), (20.0, 25.0));
        // a rescan that finds the next slide later lets the manual one run up to it
        db.replace_detected_slides(
            &scan,
            &[
                slide("c", "detected", &[(15.0, 25.0)]),
                slide("d", "detected", &[(30.0, 40.0)]),
            ],
        )
        .unwrap();
        let m = db.slide("m").unwrap().appearances;
        assert_eq!((m[0].start, m[0].end), (20.0, 30.0));
        db.delete_slide("d").unwrap();
        // deleting a capture gives its time back to the slide it cut short
        db.add_slide(&slide("m4", "manual", &[(18.0, 100.0)]))
            .unwrap();
        assert_eq!(db.slide("c").unwrap().appearances[0].end, 18.0);
        db.delete_slide("m4").unwrap();
        assert_eq!(db.slide("c").unwrap().appearances[0].end, 20.0);
        // ...but not past a slide that starts where the capture did
        db.add_slide(&slide("m5", "manual", &[(20.0, 100.0)]))
            .unwrap();
        db.delete_slide("m5").unwrap();
        assert_eq!(db.slide("c").unwrap().appearances[0].end, 20.0);
        // a capture just before the next slide gives way to it
        db.add_slide(&slide("m3", "manual", &[(14.8, 30.0)]))
            .unwrap();
        let m3 = db.slide("m3").unwrap().appearances;
        assert_eq!((m3[0].start, m3[0].end), (14.8, 15.0));
        db.delete_slide("m3").unwrap();
        let ids: Vec<_> = db
            .slides("r")
            .unwrap()
            .iter()
            .map(|s| s.id.clone())
            .collect();
        assert_eq!(ids, vec!["c", "m"]);

        assert!(db.set_slide_hidden("c", true).unwrap().hidden);
        assert_eq!(db.delete_slide("m").unwrap().as_deref(), Some("/img/m.jpg"));
        assert_eq!(db.slides("r").unwrap()[0].idx, 0);
        db.delete_recording("r").unwrap();
        assert!(db.slides("r").unwrap().is_empty());
    }
}
