/* Accord saves: the My linter lists kept in this browser (IndexedDB: localStorage is too small for a large CSV). */
(function (root) {
  'use strict';
  var CURRENT = 'accord.linter.current';

  // What the list of saves shows, without reading the saves themselves.
  // { id, name, created, updated, rules, decided }
  function create(name, now) {
    return { id: now.toString(36) + Math.random().toString(36).slice(2, 8), name: name, created: now, updated: now, rules: 0, decided: 0 };
  }
  function newestFirst(list) { return list.slice().sort(function (a, b) { return b.updated - a.updated; }); }

  function wait(req) {
    return new Promise(function (ok, ko) { req.onsuccess = function () { ok(req.result); }; req.onerror = function () { ko(req.error); }; });
  }
  function done(tx) {
    return new Promise(function (ok, ko) {
      tx.oncomplete = function () { ok(); };
      tx.onerror = tx.onabort = function () { ko(tx.error || new Error('The save was interrupted.')); };
    });
  }

  function open() {
    if (!root.indexedDB) return Promise.reject(new Error('This browser has no storage for saves.'));
    var req = root.indexedDB.open('accord', 1);
    req.onupgradeneeded = function () {
      req.result.createObjectStore('meta', { keyPath: 'id' });
      req.result.createObjectStore('data');
    };
    return wait(req).then(function (db) {
      var both = ['meta', 'data'];
      return {
        list: function () { return wait(db.transaction('meta').objectStore('meta').getAll()).then(newestFirst); },
        load: function (id) { return wait(db.transaction('data').objectStore('data').get(id)); },
        // the content is copied before put returns: the caller may go on changing its state
        put: function (meta, data) {
          var tx = db.transaction(both, 'readwrite');
          tx.objectStore('meta').put(meta);
          if (data) tx.objectStore('data').put(data, meta.id);
          return done(tx);
        },
        remove: function (id) {
          var tx = db.transaction(both, 'readwrite');
          tx.objectStore('meta').delete(id); tx.objectStore('data').delete(id);
          return done(tx);
        }
      };
    });
  }

  var api = { CURRENT: CURRENT, create: create, newestFirst: newestFirst, open: open };
  if (root.document) root.AccordSaves = api;
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
})(typeof window !== 'undefined' ? window : globalThis);
