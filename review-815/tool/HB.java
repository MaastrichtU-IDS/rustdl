import org.semanticweb.owlapi.apibinding.OWLManager;
import org.semanticweb.owlapi.model.*;
import org.semanticweb.owlapi.reasoner.*;
import java.io.File;
import java.util.*;
public class HB {
  public static void main(String[] a) throws Exception {
    for (String f : a) {
      try {
        OWLOntologyManager m = OWLManager.createOWLOntologyManager();
        OWLOntology o = m.loadOntologyFromOntologyDocument(new File(f));
        OWLReasoner r = new org.semanticweb.HermiT.ReasonerFactory().createReasoner(o);
        StringBuilder sb = new StringBuilder();
        if (!r.isConsistent()) { System.out.println(f + "\tINCONSISTENT"); continue; }
        TreeSet<String> u = new TreeSet<>();
        for (OWLClass c : o.getClassesInSignature()) if (!r.isSatisfiable(c)) u.add(c.getIRI().getShortForm());
        System.out.println(f + "\tunsat=" + String.join(",", u));
        r.dispose();
      } catch (Throwable t) { System.out.println(f + "\tERROR " + t.toString().replace('\n',' ')); }
    }
  }
}
