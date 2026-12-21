import com.fasterxml.jackson.databind.*;
import com.fasterxml.jackson.core.StreamReadConstraints;
import java.util.*;
import java.io.*;
import java.nio.charset.StandardCharsets;
import org.semanticweb.elk.owlapi.*;
import org.semanticweb.elk.reasoner.config.ReasonerConfiguration;
import org.semanticweb.owlapi.apibinding.OWLManager;
import org.semanticweb.owlapi.io.StringDocumentSource;
import org.semanticweb.owlapi.model.*;
import org.semanticweb.owlapi.reasoner.InferenceType;

/** Buffered ELK over full, import-free OFN snapshots. Output is a row delta after init. */
public final class ElkSession {
    private final ObjectMapper json = new ObjectMapper();
    private final OWLOntologyManager manager = OWLManager.createOWLOntologyManager();
    private final Map<String, Set<String>> previous = new HashMap<>();
    private OWLOntology live;
    private ElkReasoner reasoner;
    private int revision;

    private static Set<OWLAxiom> difference(Set<OWLAxiom> first, Set<OWLAxiom> second) {
        Set<OWLAxiom> result = new HashSet<>(first);
        result.removeAll(second);
        return result;
    }

    private ElkSession() {
        json.getFactory().setStreamReadConstraints(StreamReadConstraints.builder()
                .maxStringLength(256 << 20).build());
    }

    private String transact(String line) throws Exception {
        JsonNode request = json.readTree(line);
        if (!request.path("op").asText().equals(revision == 0 ? "init" : "replace")
                || request.path("base_revision").asInt() != revision)
            throw new IllegalArgumentException("bad operation or revision");
        String source = request.get("functional_syntax").asText();
        if (source.matches("(?s).*\\bImport\\s*\\(.*"))
            throw new IllegalArgumentException("flatten imports first");
        OWLOntology next = OWLManager.createOWLOntologyManager()
                .loadOntologyFromOntologyDocument(new StringDocumentSource(source));
        if (!next.getImportsDeclarations().isEmpty())
            throw new IllegalArgumentException("imports unsupported");
        Map<String, Object> receipt = new HashMap<>();
        if (revision == 0) {
            live = manager.createOntology(next.getAxioms());
            ElkReasonerConfiguration config = new ElkReasonerConfiguration();
            config.getElkConfiguration().setParameter(ReasonerConfiguration.NUM_OF_WORKING_THREADS, "1");
            config.getElkConfiguration().setParameter(ReasonerConfiguration.INCREMENTAL_MODE_ALLOWED, "true");
            reasoner = new ElkReasonerFactory().createReasoner(live, config);
        } else {
            Set<OWLAxiom> old = live.getAxioms(), target = next.getAxioms();
            Set<OWLAxiom> remove = difference(old, target), add = difference(target, old);
            receipt.put("add", add.size());
            receipt.put("remove", remove.size());
            manager.removeAxioms(live, remove);
            manager.addAxioms(live, add);
            reasoner.flush();
        }
        boolean consistent = reasoner.isConsistent();
        boolean incomplete = false;
        Map<String, Set<String>> rows = new HashMap<>();
        Set<String> unsat = new HashSet<>();
        if (consistent) {
            reasoner.precomputeInferences(InferenceType.CLASS_HIERARCHY);
            incomplete = reasoner.computeUnsatisfiableClasses().getIncompletenessMonitor()
                    .isIncompletenessDetected();
            Set<OWLClass> bottom = reasoner.getUnsatisfiableClasses().getEntitiesMinusBottom();
            for (OWLClass c : live.getClassesInSignature()) {
                if (c.isBuiltIn()) continue;
                String name = c.getIRI().toString();
                Set<String> supers = new HashSet<>();
                if (bottom.contains(c)) {
                    unsat.add(name);
                } else {
                    for (OWLClass p : reasoner.getSuperClasses(c, false).getFlattened())
                        if (!p.isBuiltIn()) supers.add(p.getIRI().toString());
                    for (OWLClass p : reasoner.getEquivalentClasses(c).getEntities())
                        if (!p.isBuiltIn()) supers.add(p.getIRI().toString());
                }
                if (!supers.equals(previous.put(name, supers))) rows.put(name, supers);
            }
        }
        Set<String> retired = new HashSet<>(previous.keySet());
        if (consistent) for (OWLClass c : live.getClassesInSignature()) retired.remove(c.getIRI().toString());
        previous.keySet().removeAll(retired);
        return json.writeValueAsString(Map.of("status", "ok", "revision", ++revision,
                "inconsistent", !consistent, "incomplete", incomplete, "rows", rows,
                "retired", retired, "unsatisfiable", unsat, "receipt", receipt));
    }

    public static void main(String[] args) throws Exception {
        PrintStream out = System.out;
        System.setOut(System.err);
        ElkSession session = new ElkSession();
        try (BufferedReader in = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.UTF_8))) {
            for (String line; (line = in.readLine()) != null; ) out.println(session.transact(line));
        } finally {
            if (session.reasoner != null) session.reasoner.dispose();
        }
    }
}
