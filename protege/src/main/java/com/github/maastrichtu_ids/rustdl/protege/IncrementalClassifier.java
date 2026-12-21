package com.github.maastrichtu_ids.rustdl.protege;

import com.google.gson.*;
import org.semanticweb.owlapi.apibinding.OWLManager;
import org.semanticweb.owlapi.formats.FunctionalSyntaxDocumentFormat;
import org.semanticweb.owlapi.model.*;

import java.io.*;
import java.nio.charset.StandardCharsets;
import java.util.*;
import java.util.concurrent.*;

/** One child and one committed transitive taxonomy per reasoner. Serialized by the computation lock. */
final class IncrementalClassifier implements AutoCloseable {
    private static final java.lang.ref.Cleaner CLEANER = java.lang.ref.Cleaner.create();
    private final java.lang.ref.Cleaner.Cleanable cleanup;
    private final Process process;
    Runnable afterWriteForTest;
    private final BufferedWriter input;
    private final BufferedReader output;
    private final ExecutorService io = Executors.newSingleThreadExecutor(task -> {
        Thread thread = new Thread(task, "rustdl-jsonl");
        thread.setDaemon(true);
        return thread;
    });
    private static final Gson JSON = new GsonBuilder().disableHtmlEscaping().create();
    private Set<OWLAxiom> source;
    private Map<String, Set<String>> rows = Collections.emptyMap();
    private long revision;
    private boolean local;

    IncrementalClassifier() throws IOException {
        process = new ProcessBuilder(RustdlBinary.resolve().toString(), "incremental", "--jsonl")
            .redirectError(ProcessBuilder.Redirect.INHERIT).start();
        // Capture resources only. A reference back to the classifier would
        // keep the cleaner's referent alive indefinitely.
        Process child = process;
        ExecutorService executor = io;
        cleanup = CLEANER.register(this, () -> {
            child.destroyForcibly();
            executor.shutdownNow();
        });
        input = new BufferedWriter(new OutputStreamWriter(process.getOutputStream(), StandardCharsets.UTF_8));
        output = new BufferedReader(new InputStreamReader(process.getInputStream(), StandardCharsets.UTF_8));
    }

    long revision() { return revision; }
    boolean local() { return local; }
    private volatile boolean cancelled;
    boolean cancelled() { return cancelled; }
    void cancel() {
        cancelled = true;
        close();
    }

    @Override public void close() {
        cleanup.clean();
    }

    private static String render(Set<OWLAxiom> axioms) throws Exception {
        if (axioms.isEmpty()) return "Ontology()";
        OWLOntologyManager manager = OWLManager.createOWLOntologyManager();
        OWLOntology ontology = manager.createOntology(axioms);
        FunctionalSyntaxDocumentFormat format = new FunctionalSyntaxDocumentFormat();
        // Implicit declarations on a removal could delete still-live names.
        format.setAddMissingTypes(false);
        ByteArrayOutputStream bytes = new ByteArrayOutputStream();
        manager.saveOntology(ontology, format, bytes);
        return bytes.toString(StandardCharsets.UTF_8);
    }

    private static String difference(Set<OWLAxiom> a, Set<OWLAxiom> b) throws Exception {
        Set<OWLAxiom> delta = new HashSet<>();
        for (OWLAxiom ax : a) if (!b.contains(ax)) delta.add(ax);
        return render(delta);
    }

    RustdlJson.ClassifyJson classify(Set<OWLAxiom> next, Set<OWLClass> signature, long seconds) throws Exception {
        JsonObject request = new JsonObject();
        if (source == null) {
            request.addProperty("op", "init");
            request.addProperty("functional_syntax", render(next));
        } else {
            request.addProperty("op", "apply");
            request.addProperty("base_revision", revision);
            request.addProperty("additions", difference(next, source));
            request.addProperty("removals", difference(source, next));
        }
        // Bound both the write and the read. A timed-out process is discarded
        // since a write may have committed even if the reply was lost.
        Future<JsonObject> response = io.submit(() -> {
            JSON.toJson(request, input);
            input.write('\n');
            input.flush();
            if (afterWriteForTest != null) afterWriteForTest.run();
            String line = output.readLine();
            if (line == null) throw new EOFException("incremental process exited");
            return JsonParser.parseString(line).getAsJsonObject();
        });
        JsonObject reply = response.get(seconds, TimeUnit.SECONDS);
        check(number(reply, "schema_version") == 1 && "ok".equals(reply.get("status").getAsString()));
        check(number(reply, "revision") == revision + 1);
        check(revision == 0 ? reply.get("base_revision").isJsonNull()
            : number(reply, "base_revision") == revision);
        // Keep all warning channels of the original classifier on uncertain answers.
        check(new JsonPrimitive(true).equals(reply.get("completeness_guaranteed"))
            && new JsonPrimitive(false).equals(reply.get("consistency_undetermined"))
            && new JsonPrimitive(false).equals(reply.get("inconsistent"))
            && number(reply, "dropped") == 0);
        Set<String> retired = names(reply.get("retired"));
        Set<String> added = names(reply.get("added"));
        Set<String> unsat = names(reply.get("unsatisfiable"));
        Map<String, Set<String>> staged = new HashMap<>(rows);
        for (String name : retired) check(staged.remove(name) != null);
        for (Map.Entry<String,JsonElement> row : reply.getAsJsonObject("rows").entrySet()) {
            String name = row.getKey();
            check(!retired.contains(name));
            check(added.remove(name) == !rows.containsKey(name));
            staged.put(name, names(row.getValue()));
        }
        check(added.isEmpty() && staged.keySet().containsAll(unsat));
        int expected = 0;
        for (OWLClass c : signature) {
            if (c.isOWLThing() || c.isOWLNothing()) continue;
            check(staged.containsKey(c.getIRI().toString()));
            expected++;
        }
        check(staged.size() == expected);
        if (revision > 0) {
            JsonObject receipt = reply.getAsJsonObject("receipt");
            check(number(receipt, "base_revision") == revision
                && number(receipt, "revision") == revision + 1
                && number(receipt, "changed") == reply.getAsJsonObject("rows").size()
                && number(receipt, "retired") == retired.size()
                && number(receipt, "added") == reply.getAsJsonArray("added").size());
        }
        RustdlJson.ClassifyJson result = hierarchy(staged, unsat);
        local = revision > 0 && "local".equals(reply.getAsJsonObject("receipt")
            .getAsJsonObject("update").get("kind").getAsString());
        source = next;
        rows = staged;
        revision++;
        return result;
    }

    private static long number(JsonObject object, String field) throws IOException {
        JsonPrimitive p = object.getAsJsonPrimitive(field);
        check(p.isNumber());
        return Long.parseLong(p.getAsString());
    }

    private static void check(boolean ok) throws IOException {
        if (!ok) throw new IOException("invalid or non-definitive incremental response");
    }

    private static Set<String> names(JsonElement value) throws IOException {
        Set<String> result = new HashSet<>();
        for (JsonElement name : value.getAsJsonArray()) {
            check(name.getAsJsonPrimitive().isString() && result.add(name.getAsString()));
        }
        return result;
    }

    // Equivalent classes have identical closure rows. A strict parent is
    // direct iff no other strict parent has it as a strict superclass.
    static RustdlJson.ClassifyJson hierarchy(Map<String, Set<String>> rows, Set<String> unsat)
            throws IOException {
        RustdlJson.ClassifyJson result = new RustdlJson.ClassifyJson();
        result.schema_version = 1;
        result.consistent = true;
        result.unsatisfiable = new ArrayList<>(unsat);
        result.equivalent_groups = new ArrayList<>();
        result.direct_subsumptions = new ArrayList<>();
        Set<String> grouped = new HashSet<>();
        for (Map.Entry<String,Set<String>> entry : rows.entrySet()) {
            String s = entry.getKey();
            Set<String> row = entry.getValue();
            if (unsat.contains(s)) { check(row.isEmpty()); continue; }
            check(row.contains(s));
            List<String> peers = new ArrayList<>();
            Set<String> direct = new HashSet<>(row);
            for (String p : row) {
                Set<String> above = rows.get(p);
                check(above != null && !unsat.contains(p) && row.containsAll(above));
                if (above.contains(s)) {
                    peers.add(p);
                    direct.remove(p);
                } else {
                    for (String q : above) if (!rows.get(q).contains(p)) direct.remove(q);
                }
            }
            if (peers.size() > 1 && grouped.add(s)) {
                grouped.addAll(peers);
                result.equivalent_groups.add(peers);
            }
            for (String p : direct) result.direct_subsumptions.add(Arrays.asList(s, p));
        }
        return result;
    }
}
