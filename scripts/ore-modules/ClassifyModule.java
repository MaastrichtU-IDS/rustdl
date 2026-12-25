import java.io.File;
import java.util.HashSet;
import org.semanticweb.HermiT.Configuration;
import org.semanticweb.HermiT.Reasoner;
import org.semanticweb.owlapi.apibinding.OWLManager;

// One fresh HermiT process per module. Only accept output after exit 0.
public class ClassifyModule {
    public static void main(String[] args) throws Exception {
        var manager = OWLManager.createOWLOntologyManager();
        var o = manager.loadOntologyFromOntologyDocument(new File(args[0]));
        var config = new Configuration();
        config.existentialStrategyType = Configuration.ExistentialStrategyType.INDIVIDUAL_REUSE;
        var r = new Reasoner.ReasonerFactory().createReasoner(o, config);
        try {
            if (!r.isConsistent()) throw new AssertionError("Inconsistent module");
            for (var a : o.getClassesInSignature()) {
                if (a.isBuiltIn()) continue;
                if (!r.isSatisfiable(a)) {
                    System.out.println(a.getIRI() + "\t-");
                    continue;
                }
                var supers = new HashSet<>(r.getSuperClasses(a, false).getFlattened());
                supers.addAll(r.getEquivalentClasses(a).getEntities());
                for (var b : supers)
                    if (!b.isBuiltIn() && !a.equals(b)) System.out.println(a.getIRI() + "\t" + b.getIRI());
            }
        } finally {
            r.dispose();
        }
    }
}
