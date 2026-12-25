import java.nio.file.*;
import java.util.*;
import org.semanticweb.HermiT.Configuration;
import org.semanticweb.HermiT.Reasoner;
import org.semanticweb.owlapi.apibinding.OWLManager;
import org.semanticweb.owlapi.model.*;
import org.semanticweb.owlapi.reasoner.OWLReasoner;
import uk.ac.manchester.cs.owlapi.modularity.*;

// Run from scripts/ore-modules with the OWLAPI/HermiT classpath in README.md.
public class ModuleAudit {
    static final OWLOntologyManager manager = OWLManager.createOWLOntologyManager();
    static final OWLDataFactory df = manager.getOWLDataFactory();
    static final String OBO = "http://purl.obolibrary.org/obo/";

    static OWLClass cls(String name) {
        return df.getOWLClass(IRI.create(name.replace("obo:", OBO)));
    }

    static OWLOntology load(Path file) throws Exception {
        return manager.loadOntologyFromOntologyDocument(file.toFile());
    }

    static OWLReasoner reasoner(OWLOntology ontology) {
        var config = new Configuration();
        config.existentialStrategyType = Configuration.ExistentialStrategyType.INDIVIDUAL_REUSE;
        var r = new Reasoner.ReasonerFactory().createReasoner(ontology, config);
        if (!r.isConsistent()) throw new AssertionError("Inconsistent module");
        return r;
    }

    // Check the whole justification and each single-axiom deletion. Keep
    // both query names in the signature even if their last use disappears.
    static void check(OWLOntology source, String file, String sub, String sup) throws Exception {
        var a = cls("obo:" + sub);
        var b = sup == null ? df.getOWLNothing() : cls("obo:" + sup);
        var axioms = new ArrayList<>(load(Path.of(file)).getLogicalAxioms());
        if (!source.getLogicalAxioms().containsAll(axioms)) throw new AssertionError(file);
        for (int j = -1; j < axioms.size(); j++) {
            Set<OWLAxiom> test = new HashSet<>(axioms);
            if (j >= 0) test.remove(axioms.get(j));
            test.add(df.getOWLDeclarationAxiom(a));
            if (sup != null) test.add(df.getOWLDeclarationAxiom(b));
            var o = manager.createOntology(test);
            var r = new Reasoner.ReasonerFactory().createReasoner(o);
            try {
                if (!r.isConsistent() || (j < 0 && sup != null && !r.isSatisfiable(a))
                        || r.isEntailed(df.getOWLSubClassOfAxiom(a, b)) != (j == -1))
                    throw new AssertionError(file + " deletion " + j);
            } finally {
                r.dispose();
                manager.removeOntology(o);
            }
        }
        System.out.println(file + " minimal " + axioms.size());
    }

    static void extract(OWLOntology source, String id, Path output) throws Exception {
        var extractor = new SyntacticLocalityModuleExtractor(manager, source, ModuleType.STAR);
        Files.createDirectories(output);
        int index = 0;
        for (String line : Files.readAllLines(Path.of(id + ".tsv"))) {
            var fields = line.split("\t");
            Set<OWLEntity> seed = new HashSet<>();
            for (int k = 2; k < fields.length; k++) seed.add(cls(fields[k]));
            if (!source.getSignature().containsAll(seed)) throw new AssertionError(line);
            var module = extractor.extract(seed);
            // Retain the intact module for query checks, even for rows
            // whose complete classification used only a smaller subset.
            for (String kind : fields[0].equals("star") ? List.of("star") : List.of("star", "slice")) {
                var axioms = new HashSet<>(module);
                if (kind.equals("slice")) {
                    axioms.removeIf(ax -> ax.getClassesInSignature().stream().anyMatch(c -> !c.isBuiltIn())
                            && Collections.disjoint(ax.getClassesInSignature(), seed));
                }
                // Preserve extractor iteration order. In these two OFN
                // inputs logical axioms and declarations render as OFN.
                Path file = output.resolve(index + "." + kind + ".ofn");
                try (var writer = Files.newBufferedWriter(file)) {
                    writer.write("Ontology(\n");
                    for (var ax : module) {
                        if (axioms.contains(ax) && (ax.isLogicalAxiom() || ax instanceof OWLDeclarationAxiom))
                            writer.write(ax + "\n");
                    }
                    writer.write(")\n");
                }
            }
            index++;
        }
    }

    public static void main(String[] args) throws Exception {
        var o = load(Path.of(args[1]));
        switch (args[0]) {
            case "extract" -> extract(o, args[2], Path.of(args[3]));
            case "check" -> {
                String id = args[2];
                check(o, id + ".core.owl", "UBERON_0002126", null);
                if (id.equals("11196"))
                    check(o, id + ".named.owl", "CL_1000359", "UBERON_0005636");
                else if (id.equals("11553"))
                    check(o, id + ".named.owl", "UBERON_0000056", "UBERON_0005173");
                else throw new IllegalArgumentException(id);
            }
            case "probe" -> {
                var row = Files.readAllLines(Path.of(args[2] + ".tsv")).get(Integer.parseInt(args[3])).split("\t");
                if (args[1].endsWith(".slice.ofn")) throw new IllegalArgumentException("Use intact STAR");
                var r = reasoner(o);
                try {
                    Set<OWLClassExpression> query = new HashSet<>();
                    query.add(cls(row[2]));
                    for (int k = 3; k < row.length; k++) query.add(df.getOWLObjectComplementOf(cls(row[k])));
                    boolean ok = r.isSatisfiable(df.getOWLObjectIntersectionOf(query));
                    System.out.println(ok ? "refuted " + (row.length - 3) : "unresolved");
                } finally {
                    r.dispose();
                }
            }
            default -> throw new IllegalArgumentException(args[0]);
        }
    }
}
